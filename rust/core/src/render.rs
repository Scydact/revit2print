//! Assembly map and exploded view images (RGB), plus PNG encoding.
//! Text uses the public-domain font8x8 bitmap font.

use font8x8::UnicodeFonts;

pub const PIECE_COLOURS: [[u8; 3]; 10] = [
    [230, 90, 70], [70, 140, 220], [90, 180, 90], [220, 170, 50], [160, 100, 200],
    [60, 190, 190], [240, 130, 170], [130, 110, 80], [120, 160, 40], [90, 90, 170],
];

pub struct Img {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u8>, // RGB
}

impl Img {
    pub fn new(w: usize, h: usize, bg: [u8; 3]) -> Img {
        let mut px = Vec::with_capacity(w * h * 3);
        for _ in 0..w * h {
            px.extend_from_slice(&bg);
        }
        Img { w, h, px }
    }
    #[inline]
    pub fn set(&mut self, x: i64, y: i64, c: [u8; 3]) {
        if x >= 0 && y >= 0 && (x as usize) < self.w && (y as usize) < self.h {
            let i = (y as usize * self.w + x as usize) * 3;
            self.px[i..i + 3].copy_from_slice(&c);
        }
    }
    pub fn rect(&mut self, r: [f64; 4], outline: [u8; 3], fill: Option<[u8; 3]>) {
        let (x0, y0, x1, y1) = (r[0].round() as i64, r[1].round() as i64, r[2].round() as i64, r[3].round() as i64);
        if let Some(f) = fill {
            for y in y0..=y1 {
                for x in x0..=x1 {
                    self.set(x, y, f);
                }
            }
        }
        for x in x0..=x1 {
            self.set(x, y0, outline);
            self.set(x, y1, outline);
        }
        for y in y0..=y1 {
            self.set(x0, y, outline);
            self.set(x1, y, outline);
        }
    }
    pub fn text(&mut self, x: f64, y: f64, s: &str, c: [u8; 3]) {
        let (x, y) = (x.round() as i64, y.round() as i64);
        for (k, ch) in s.chars().enumerate() {
            let g = font8x8::BASIC_FONTS.get(ch).or_else(|| font8x8::BASIC_FONTS.get('?')).unwrap();
            for (row, bits) in g.iter().enumerate() {
                for col in 0..8 {
                    if bits & (1 << col) != 0 {
                        self.set(x + 7 * k as i64 + col, y + row as i64, c);
                    }
                }
            }
        }
    }
    /// Text at k times the font size.
    pub fn text_k(&mut self, x: f64, y: f64, s: &str, c: [u8; 3], k: i64) {
        let (x, y) = (x.round() as i64, y.round() as i64);
        for (n, ch) in s.chars().enumerate() {
            let g = font8x8::BASIC_FONTS.get(ch).or_else(|| font8x8::BASIC_FONTS.get('?')).unwrap();
            for (row, bits) in g.iter().enumerate() {
                for col in 0..8 {
                    if bits & (1 << col) != 0 {
                        for dy in 0..k {
                            for dx in 0..k {
                                self.set(x + k * (7 * n as i64 + col) + dx, y + k * row as i64 + dy, c);
                            }
                        }
                    }
                }
            }
        }
    }
    /// Line `t` pixels thick.
    pub fn line(&mut self, a: [f64; 2], b: [f64; 2], c: [u8; 3], t: f64) {
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let len = (dx * dx + dy * dy).sqrt().max(1e-9);
        let (nx, ny) = (-dy / len, dx / len);
        let steps = len.ceil() as i64 * 2;
        let half = (t - 1.0) / 2.0;
        for i in 0..=steps {
            let f = i as f64 / steps.max(1) as f64;
            let (x, y) = (a[0] + dx * f, a[1] + dy * f);
            let mut o = -half;
            while o <= half + 1e-9 {
                self.set((x + nx * o).round() as i64, (y + ny * o).round() as i64, c);
                o += 0.5;
            }
        }
    }
    pub fn paste(&mut self, o: &Img, ox: usize, oy: usize) {
        for y in 0..o.h.min(self.h.saturating_sub(oy)) {
            let w = o.w.min(self.w.saturating_sub(ox));
            let d = ((oy + y) * self.w + ox) * 3;
            self.px[d..d + w * 3].copy_from_slice(&o.px[y * o.w * 3..y * o.w * 3 + w * 3]);
        }
    }
    pub fn png(&self) -> Vec<u8> {
        let mut out = vec![];
        {
            let mut e = png::Encoder::new(&mut out, self.w as u32, self.h as u32);
            e.set_color(png::ColorType::Rgb);
            e.set_depth(png::BitDepth::Eight);
            let mut wr = e.write_header().unwrap();
            wr.write_image_data(&self.px).unwrap();
        }
        out
    }
}

/// Piece placement data needed by the images.
pub struct PieceView<'a> {
    pub label: String,
    pub plate: usize,
    pub cell: [usize; 3],
    pub min: [f64; 3],
    pub size: [f64; 3],
    pub tris: &'a [[[f32; 3]; 3]],
}

/// Plan + elevation map of piece boxes (blue plan, red elevation).
pub fn assembly_map(pieces: &[PieceView], size: [f64; 3], scale: f64) -> Img {
    let s = 2.0;
    let pad = 20.0;
    let w = (size[0] * s) as usize + 2 * pad as usize;
    let h1 = (size[1] * s).floor();
    let h2 = (size[2] * s).floor();
    let mut im = Img::new(w, (h1 + h2 + 3.0 * pad + 20.0) as usize, [255; 3]);
    let black = [0, 0, 0];
    let (blue, red) = ([0, 0, 255], [255, 0, 0]);
    im.text(pad, 2.0, &format!("PLAN (top)  1:{}  {:.0} x {:.0} x {:.0} mm", g(scale), size[0], size[1], size[2]), black);
    im.text(pad, h1 + 2.0 * pad + 2.0, "ELEVATION (front, -Y)", black);
    for p in pieces {
        let ([x0, y0, z0], [sx, sy, sz]) = (p.min, p.size);
        let r = [pad + x0 * s, pad + 12.0 + (size[1] - y0 - sy) * s, pad + (x0 + sx) * s, pad + 12.0 + (size[1] - y0) * s];
        im.rect(r, blue, None);
        let r2 = [pad + x0 * s, h1 + 3.0 * pad + 12.0 + (size[2] - z0 - sz) * s, pad + (x0 + sx) * s, h1 + 3.0 * pad + 12.0 + (size[2] - z0) * s];
        im.rect(r2, red, None);
        let lbl = format!("{} pl{}", p.label, p.plate);
        im.text(r[0] + 4.0, r[1] + 4.0 + 10.0 * p.cell[2] as f64, &lbl, blue);
        im.text(r2[0] + 4.0, r2[1] + 4.0 + 10.0 * p.cell[1] as f64, &lbl, red);
    }
    im
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn unit(a: [f64; 3]) -> [f64; 3] {
    let n = dot(a, a).sqrt().max(1e-30);
    [a[0] / n, a[1] / n, a[2] / n]
}

/// Two iso views of the pieces pulled apart along their cut grid.
pub fn exploded_view(pieces: &[PieceView], labels: bool, floors: bool) -> Img {
    let mut sizes: Vec<f64> = pieces.iter().map(|p| p.size.iter().cloned().fold(0.0, f64::max)).collect();
    sizes.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let med = if sizes.is_empty() { 0.0 } else if sizes.len() % 2 == 1 { sizes[sizes.len() / 2] } else { 0.5 * (sizes[sizes.len() / 2 - 1] + sizes[sizes.len() / 2]) };
    let gap = (0.12 * med).max(10.0);
    // floor mode: storeys lifted well apart so each floor is visible
    let zgap = if floors { 3.0 * gap } else { gap };
    let off: Vec<[f64; 3]> = pieces.iter().map(|p| [p.cell[0] as f64 * gap, p.cell[1] as f64 * gap, p.cell[2] as f64 * zgap]).collect();
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    let mut cen = vec![];
    for (p, o) in pieces.iter().zip(&off) {
        let mut c = [0f64; 3];
        let mut n = 0.0f64;
        for t in p.tris {
            for v in t {
                for k in 0..3 {
                    let x = v[k] as f64 + o[k];
                    lo[k] = lo[k].min(x);
                    hi[k] = hi[k].max(x);
                    c[k] += x;
                }
                n += 1.0;
            }
        }
        cen.push([c[0] / n.max(1.0f64), c[1] / n.max(1.0f64), c[2] / n.max(1.0f64)]);
    }
    let c = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, (lo[2] + hi[2]) / 2.0];
    let light = unit([0.4, -0.5, 0.75]);
    // view axes and the projected extent of the content (right, up)
    let axes = |dirv: [f64; 3]| {
        let d = unit(dirv);
        let r = unit(cross(d, [0.0, 0.0, 1.0]));
        let u = cross(r, d);
        let mut pr = (f64::INFINITY, f64::NEG_INFINITY);
        let mut pu = (f64::INFINITY, f64::NEG_INFINITY);
        for x in [lo[0], hi[0]] {
            for y in [lo[1], hi[1]] {
                for z in [lo[2], hi[2]] {
                    let q = sub([x, y, z], c);
                    let (a, b) = (dot(q, r), dot(q, u));
                    pr = (pr.0.min(a), pr.1.max(a));
                    pu = (pu.0.min(b), pu.1.max(b));
                }
            }
        }
        (d, r, u, pr, pu)
    };
    let views = [[-1.0, 1.3, -0.8], [1.0, -1.3, -0.8]];
    // canvas shaped like the content (a tall stack of storeys gets a tall image), about
    // the pixels of a 900 x 640 view
    let aspect = views.iter().map(|&v| {
        let (_, _, _, pr, pu) = axes(v);
        (pr.1 - pr.0) / (pu.1 - pu.0).max(1e-9)
    }).fold(0.0, f64::max).clamp(0.2, 5.0);
    let area = 900.0 * 640.0;
    let w = ((area * aspect).sqrt().round() as usize).clamp(360, 1400);
    let h = ((area / w as f64).round() as usize).clamp(400, 1800);

    let shot = |dirv: [f64; 3]| -> Img {
        let (d, r, u, pr, pu) = axes(dirv);
        let span = ((pr.1 - pr.0) / w as f64).max((pu.1 - pu.0) / h as f64).max(1e-9) * 1.06;
        let mut img = Img::new(w, h, [255; 3]);
        let mut zb = vec![f32::INFINITY; w * h];
        let proj = |p: [f64; 3]| {
            let q = sub(p, c);
            [dot(q, r) / span + w as f64 / 2.0, -dot(q, u) / span + h as f64 / 2.0, dot(q, d)]
        };
        for (k, (p, o)) in pieces.iter().zip(&off).enumerate() {
            let col = PIECE_COLOURS[k % PIECE_COLOURS.len()];
            for t in p.tris {
                let v: [[f64; 3]; 3] = std::array::from_fn(|i| [t[i][0] as f64 + o[0], t[i][1] as f64 + o[1], t[i][2] as f64 + o[2]]);
                let nrm = unit(cross(sub(v[1], v[0]), sub(v[2], v[0])));
                let sh = 0.35 + 0.65 * dot(nrm, light).abs();
                let cc = [(col[0] as f64 * sh) as u8, (col[1] as f64 * sh) as u8, (col[2] as f64 * sh) as u8];
                let s = [proj(v[0]), proj(v[1]), proj(v[2])];
                raster(&mut img, &mut zb, s, cc);
            }
        }
        if labels {
            for (p, q) in pieces.iter().zip(&cen) {
                let qq = proj(*q);
                img.rect([qq[0] - 14.0, qq[1] - 7.0, qq[0] + 14.0, qq[1] + 7.0], [0; 3], Some([255; 3]));
                img.text(qq[0] - 11.0, qq[1] - 4.0, &p.label, [0; 3]);
            }
        }
        img
    };
    let a = shot(views[0]);
    let b = shot(views[1]);
    let mut out = Img::new(2 * w, h + 22, [255; 3]);
    out.paste(&a, 0, 22);
    out.paste(&b, w, 22);
    out.text(8.0, 7.0, &format!("EXPLODED VIEW  {} pieces  (front-left and back-right)", pieces.len()), [0; 3]);
    out
}

/// The named pieces (labels, e.g. "P12") alone, offset as in `exploded_view`, seen from
/// `az` degrees right of the front and `el` degrees above, framed close: for checking cuts.
pub fn pieces_view(pieces: &[PieceView], names: &[String], floors: bool, az: f64, el: f64, w: usize, h: usize) -> Img {
    let mut sizes: Vec<f64> = pieces.iter().map(|p| p.size.iter().cloned().fold(0.0, f64::max)).collect();
    sizes.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let med = if sizes.is_empty() { 0.0 } else { sizes[sizes.len() / 2] };
    let gap = (0.12 * med).max(10.0);
    let zgap = if floors { 3.0 * gap } else { gap };
    let sel: Vec<usize> = (0..pieces.len()).filter(|&i| names.iter().any(|n| n == &pieces[i].label)).collect();
    let off = |p: &PieceView| [p.cell[0] as f64 * gap, p.cell[1] as f64 * gap, p.cell[2] as f64 * zgap];
    let (a, e) = (az.to_radians(), el.to_radians());
    let cam = [a.sin() * e.cos(), -a.cos() * e.cos(), e.sin()];
    let d = [-cam[0], -cam[1], -cam[2]];
    let r = unit(cross(d, [0.0, 0.0, 1.0]));
    let u = cross(r, d);
    let (mut pr, mut pu) = ((f64::INFINITY, f64::NEG_INFINITY), (f64::INFINITY, f64::NEG_INFINITY));
    for &i in &sel {
        let o = off(&pieces[i]);
        for v in pieces[i].tris.iter().flatten() {
            let q = [v[0] as f64 + o[0], v[1] as f64 + o[1], v[2] as f64 + o[2]];
            pr = (pr.0.min(dot(q, r)), pr.1.max(dot(q, r)));
            pu = (pu.0.min(dot(q, u)), pu.1.max(dot(q, u)));
        }
    }
    let mut img = Img::new(w, h + 22, [255; 3]);
    img.text(8.0, 7.0, &format!("{}  (view {} deg right of front, {} deg above)", if sel.is_empty() { format!("no piece named {}", names.join(", ")) } else { names.join(", ") }, g(az), g(el)), [0; 3]);
    if sel.is_empty() {
        return img;
    }
    let (mr, mu) = ((pr.0 + pr.1) / 2.0, (pu.0 + pu.1) / 2.0);
    let span = ((pr.1 - pr.0) / w as f64).max((pu.1 - pu.0) / h as f64).max(1e-9) * 1.08;
    let light = unit([0.4, -0.5, 0.75]);
    let mut zb = vec![f32::INFINITY; w * (h + 22)];
    let proj = |q: [f64; 3]| [(dot(q, r) - mr) / span + w as f64 / 2.0, -(dot(q, u) - mu) / span + h as f64 / 2.0 + 22.0, dot(q, d)];
    for &i in &sel {
        let (p, o) = (&pieces[i], off(&pieces[i]));
        let col = PIECE_COLOURS[i % PIECE_COLOURS.len()];
        for t in p.tris {
            let v: [[f64; 3]; 3] = std::array::from_fn(|j| [t[j][0] as f64 + o[0], t[j][1] as f64 + o[1], t[j][2] as f64 + o[2]]);
            let nrm = unit(cross(sub(v[1], v[0]), sub(v[2], v[0])));
            let sh = 0.35 + 0.65 * dot(nrm, light).abs();
            raster(&mut img, &mut zb, [proj(v[0]), proj(v[1]), proj(v[2])], [(col[0] as f64 * sh) as u8, (col[1] as f64 * sh) as u8, (col[2] as f64 * sh) as u8]);
        }
    }
    for &i in &sel {
        let o = off(&pieces[i]);
        let (mut cc, mut m) = ([0.0; 3], 0.0);
        for v in pieces[i].tris.iter().flatten() {
            for k in 0..3 {
                cc[k] += v[k] as f64 + o[k];
            }
            m += 1.0;
        }
        let q = proj([cc[0] / m, cc[1] / m, cc[2] / m]);
        img.rect([q[0] - 14.0, q[1] - 7.0, q[0] + 14.0, q[1] + 7.0], [0; 3], Some([255; 3]));
        img.text(q[0] - 11.0, q[1] - 4.0, &pieces[i].label, [0; 3]);
    }
    img
}

/// Input preview: the cleaned model at print size in one iso view, the printer
/// bed footprint beside it, and a map-style scale bar in real metres with its
/// printed length. `pts` in model mm (min corner at the origin).
pub fn preview(pts: &[[f64; 3]], f: &[[u32; 3]], size: [f64; 3], scale: f64, from_scale: f64, bed: [f64; 3]) -> Img {
    let (w, h) = (960usize, 640usize);
    let top = 92.0;
    let big = size[0].max(size[1]).max(size[2]).max(1.0);
    // scale bar: a round real length about 40% of the model width
    let want_m = 0.65 * size[0].max(big * 0.3) * scale / 1000.0;
    let p10 = 10f64.powf(want_m.log10().floor());
    let real_m = [5.0, 2.0, 1.0].iter().map(|k| k * p10).find(|&v| v <= want_m).unwrap_or(p10);
    let bar = real_m * 1000.0 / scale;
    let gap = 0.12 * big;
    let bar_y = -0.5 * gap;
    // bed footprint to the right of the model
    let bx0 = size[0] + gap;
    let corners: Vec<[f64; 3]> = vec![
        [0.0, 0.0, 0.0], [size[0], size[1], size[2]], [0.0, bar_y - gap * 0.6, 0.0],
        [bx0, 0.0, 0.0], [bx0 + bed[0], bed[1], 0.0],
    ];
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for c in &corners {
        for k in 0..3 {
            lo[k] = lo[k].min(c[k]);
            hi[k] = hi[k].max(c[k]);
        }
    }
    let c = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, (lo[2] + hi[2]) / 2.0];
    let d = unit([-1.0, 1.3, -0.8]);
    let r = unit(cross(d, [0.0, 0.0, 1.0]));
    let u = cross(r, d);
    let mut pr = (f64::INFINITY, f64::NEG_INFINITY);
    let mut pu = (f64::INFINITY, f64::NEG_INFINITY);
    for x in [lo[0], hi[0]] {
        for y in [lo[1], hi[1]] {
            for z in [lo[2], hi[2]] {
                let q = sub([x, y, z], c);
                pr = (pr.0.min(dot(q, r)), pr.1.max(dot(q, r)));
                pu = (pu.0.min(dot(q, u)), pu.1.max(dot(q, u)));
            }
        }
    }
    let (vw, vh) = (w as f64 - 40.0, h as f64 - top - 30.0);
    let span = ((pr.1 - pr.0) / vw).max((pu.1 - pu.0) / vh).max(1e-9) * 1.04;
    let (cx, cy) = (w as f64 / 2.0 - (pr.0 + pr.1) / 2.0 / span, top + vh / 2.0 + 10.0 + (pu.0 + pu.1) / 2.0 / span);
    let proj = |p: [f64; 3]| {
        let q = sub(p, c);
        [dot(q, r) / span + cx, -dot(q, u) / span + cy, dot(q, d)]
    };
    let p2 = |p: [f64; 3]| {
        let q = proj(p);
        [q[0], q[1]]
    };
    let mut img = Img::new(w, h, [255; 3]);
    // bed footprint (light blue fill, drawn first so the model covers it if they meet)
    let bed_c = [[bx0, 0.0, 0.0], [bx0 + bed[0], 0.0, 0.0], [bx0 + bed[0], bed[1], 0.0], [bx0, bed[1], 0.0]];
    let mut zb = vec![f32::INFINITY; w * h];
    for t in [[0, 1, 2], [0, 2, 3]] {
        raster(&mut img, &mut zb, [proj(bed_c[t[0]]), proj(bed_c[t[1]]), proj(bed_c[t[2]])], [222, 234, 250]);
    }
    for i in 0..4 {
        img.line(p2(bed_c[i]), p2(bed_c[(i + 1) % 4]), [70, 120, 200], 2.0);
    }
    zb.iter_mut().for_each(|z| *z = f32::INFINITY);
    let light = unit([0.4, -0.5, 0.75]);
    for t in f {
        let v = t.map(|i| pts[i as usize]);
        let n = cross(sub(v[1], v[0]), sub(v[2], v[0]));
        if dot(n, n) < 1e-24 {
            continue;
        }
        let sh = 0.35 + 0.65 * dot(unit(n), light).abs();
        let col = [(190.0 * sh) as u8, (192.0 * sh) as u8, (200.0 * sh) as u8];
        raster(&mut img, &mut zb, [proj(v[0]), proj(v[1]), proj(v[2])], col);
    }
    // scale bar: 4 alternating segments along X in front of the model
    let (a, b) = (p2([0.0, bar_y, 0.0]), p2([bar, bar_y, 0.0]));
    img.line(a, b, [0; 3], 11.0);
    for k in 0..4 {
        if k % 2 == 1 {
            let f0 = k as f64 / 4.0 + 0.004;
            let f1 = (k + 1) as f64 / 4.0 - 0.004;
            let q0 = [a[0] + (b[0] - a[0]) * f0, a[1] + (b[1] - a[1]) * f0];
            let q1 = [a[0] + (b[0] - a[0]) * f1, a[1] + (b[1] - a[1]) * f1];
            img.line(q0, q1, [255; 3], 7.0);
        }
    }
    for (q, txt) in [(a, "0".to_string()), (b, format!("{} m", g(real_m)))] {
        img.text_k(q[0] - 4.0, q[1] + 10.0, &txt, [0; 3], 2);
    }
    let lbl = p2([bx0, bed[1], 0.0]);
    let bl = format!("usable bed {} x {} mm", g(bed[0].round()), g(bed[1].round()));
    let bw = 14.0 * bl.len() as f64;
    img.text_k(lbl[0].min(w as f64 - bw - 8.0).max(4.0), (lbl[1] - 22.0).max(top), &bl, [70, 120, 200], 2);
    // header
    img.text_k(16.0, 12.0, &format!("1:{}   {:.0} x {:.0} x {:.0} mm printed", g(scale), size[0], size[1], size[2]), [0; 3], 3);
    let real = size.map(|x| x * scale / 1000.0);
    let mut l2 = format!("real {:.1} x {:.1} x {:.1} m", real[0], real[1], real[2]);
    if from_scale > 0.0 {
        l2 += &format!(", file was a 1:{} model", g(from_scale));
    }
    img.text_k(16.0, 44.0, &l2, [60; 3], 2);
    img.text_k(16.0, 66.0, &format!("scale bar: {} m real = {} mm printed", g(real_m), g((bar * 10.0).round() / 10.0)), [60; 3], 2);
    img
}

/// Z-buffered flat triangle fill over pixel centres.
fn raster(img: &mut Img, zb: &mut [f32], s: [[f64; 3]; 3], c: [u8; 3]) {
    let (w, h) = (img.w as i64, img.h as i64);
    let x0 = s.iter().map(|p| p[0]).fold(f64::INFINITY, f64::min).floor().max(0.0) as i64;
    let x1 = s.iter().map(|p| p[0]).fold(f64::NEG_INFINITY, f64::max).ceil().min((w - 1) as f64) as i64;
    let y0 = s.iter().map(|p| p[1]).fold(f64::INFINITY, f64::min).floor().max(0.0) as i64;
    let y1 = s.iter().map(|p| p[1]).fold(f64::NEG_INFINITY, f64::max).ceil().min((h - 1) as f64) as i64;
    if x1 < x0 || y1 < y0 {
        return;
    }
    let e = |a: [f64; 3], b: [f64; 3], x: f64, y: f64| (b[0] - a[0]) * (y - a[1]) - (b[1] - a[1]) * (x - a[0]);
    let area = e(s[0], s[1], s[2][0], s[2][1]);
    if area.abs() < 1e-12 {
        // sub-pixel sliver: plot its vertices so thin parts stay visible
        for p in s {
            let (x, y) = (p[0] as i64, p[1] as i64);
            if x >= 0 && y >= 0 && x < w && y < h {
                let i = (y * w + x) as usize;
                if (p[2] as f32) < zb[i] {
                    zb[i] = p[2] as f32;
                    img.set(x, y, c);
                }
            }
        }
        return;
    }
    for y in y0..=y1 {
        for x in x0..=x1 {
            let (px, py) = (x as f64 + 0.5, y as f64 + 0.5);
            let w0 = e(s[1], s[2], px, py) / area;
            let w1 = e(s[2], s[0], px, py) / area;
            let w2 = 1.0 - w0 - w1;
            if w0 < -1e-9 || w1 < -1e-9 || w2 < -1e-9 {
                continue;
            }
            let z = (w0 * s[0][2] + w1 * s[1][2] + w2 * s[2][2]) as f32;
            let i = (y * w + x) as usize;
            if z < zb[i] {
                zb[i] = z;
                img.set(x, y, c);
            }
        }
    }
}

/// Python "%g"-style short number (up to 6 significant digits, no trailing zeros).
pub fn g(x: f64) -> String {
    let s = format!("{:.6}", x);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    s.to_string()
}
