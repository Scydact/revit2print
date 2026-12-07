//! The scale-independent analysis of one STL, cached between runs.

use super::*;

/// The scale-independent analysis of one STL: welded mesh in metres, Revit
/// elements, stairs and exterior visibility scores. Computed once per file and
/// export-units choice; scale, bed, threshold and min feature only affect the
/// fast steps after it, so Check and Run (and reruns) can share it.
pub struct Prepared {
    pub mesh: Mesh,
    pub starts: Vec<u32>,
    pub stairs: Vec<u32>,
    pub scores: Option<Vec<f32>>,
    /// units and from-scale options this analysis was made for ("auto", "m", ...; 0 = detect)
    pub units_opt: String,
    pub from_opt: f64,
    pub unit: String,
    pub why: String,
    /// the file was a scale model at 1:from_scale (0: a real-size export)
    pub from_scale: f64,
    /// export units -> metres (with a scale model's own scale)
    pub factor: f64,
    /// the grid (metres) the mesh was simplified on, 0 for every triangle of the export
    pub cell_m: f64,
    /// once simplified: each element's thinnest dimension (metres) as exported, so the thin
    /// check decides as it would on the full detail (merging can shave a cell off it)
    pub thickness: Option<Vec<f64>>,
    /// flat faces merged (pipeline::merge_flat) to this flatness (metres), 0 for not
    pub merge_tol_m: f64,
    seed: u64,
}

impl Prepared {
    /// Weld result in export units -> metres, elements, stairs (no visibility yet).
    /// `from_opt` > 0: the file is a scale model in mm at 1:from_opt. `name` (file
    /// name) can carry that scale ("..._1-200.stl") for the auto guess.
    pub fn new(mut m: Mesh, units_opt: &str, from_opt: f64, name: &str, seed: u64, log: &mut dyn FnMut(&str)) -> Result<Prepared, String> {
        if m.f.is_empty() {
            return Err("the STL has no triangles".into());
        }
        if !(from_opt.is_finite() && from_opt >= 0.0) {
            return Err(format!("file scale 1:{from_opt} is not valid"));
        }
        log(&format!("triangles {}", m.f.len()));
        let (unit, why, from_scale) = if from_opt > 0.0 {
            ("mm".to_string(), format!("given: a model already at print size, 1:{}", g(from_opt)), from_opt)
        } else if units_opt == "auto" {
            match guess_units(&m, name) {
                // a 3MF says its unit (read as mm): only a scale model shown by its storeys or
                // its file name changes that, not the size fallbacks ("m", "assumed" 1:100)
                Guess::Unit(u, _) if u != "mm" && super::is_3mf(name) => ("mm".to_string(), "a 3MF, in millimetres as its file says".to_string(), 0.0),
                Guess::Prescaled(_, w) if w.contains("assumed") && super::is_3mf(name) => ("mm".to_string(), "a 3MF, in millimetres as its file says".to_string(), 0.0),
                Guess::Unit(u, w) => (u.to_string(), w, 0.0),
                Guess::Prescaled(k, w) => ("mm".to_string(), w, k),
            }
        } else {
            unit_factor(units_opt).ok_or(format!("unknown units {units_opt}"))?;
            (units_opt.to_string(), "given".to_string(), 0.0)
        };
        // a scale model is scaled back to the real building: every later step
        // (stairs, exterior, thin elements, floors) then works in real metres
        let factor = unit_factor(&unit).unwrap() * if from_scale > 0.0 { from_scale } else { 1.0 };
        m.scale(factor as f32);
        log(&format!("units: {unit} ({why})"));
        if from_scale > 0.0 {
            log(&format!("scale model at 1:{}: scaled back to real size", g(from_scale)));
        }
        let starts = split_elements(&mut m);
        log(&format!("elements {}", starts.len() - 1));
        let stairs = find_stairs(&m, &starts);
        log(&format!("stairs found: {}", stairs.len()));
        Ok(Prepared { mesh: m, starts, stairs, scores: None, units_opt: units_opt.to_string(), from_opt, unit, why, from_scale, factor, cell_m: 0.0, thickness: None, merge_tol_m: 0.0, seed })
    }

    /// Redo the analysis for another units or file-scale choice (mesh is scaled back to export units first).
    pub fn change_units(self, units_opt: &str, from_opt: f64, name: &str, log: &mut dyn FnMut(&str)) -> Result<Prepared, String> {
        let mut m = self.mesh;
        m.scale((1.0 / self.factor) as f32);
        log("export units or file scale changed: redoing the analysis");
        Prepared::new(m, units_opt, from_opt, name, self.seed, log)
    }

    /// Simplified to print resolution: each element's vertices merged on a `cell_m` grid
    /// (mesh::simplify_elements), stairs and scores kept for the elements that remain. A mesh
    /// already simplified as finely or finer stays; a finer grid, or none, needs the file
    /// read again (Err(NEEDS_RELOAD...)).
    /// True when it simplified now (not before, and not with no grid).
    pub fn simplify(&mut self, cell_m: f64, rep: &mut serde_json::Map<String, serde_json::Value>, log: &mut dyn FnMut(&str)) -> Result<bool, String> {
        if self.cell_m > 0.0 {
            if cell_m < self.cell_m * 0.999 {
                return Err(format!("{NEEDS_RELOAD}the model was simplified for a coarser print"));
            }
            rep.insert("simplify".into(), json!({"cell_mm": num(self.cell_m * 1000.0), "triangles": self.mesh.f.len(), "reused": true}));
            log("print resolution: reused (simplified on an earlier run)");
            return Ok(false);
        }
        if cell_m <= 0.0 {
            return Ok(false);
        }
        let (n0, e0) = (self.mesh.f.len(), self.starts.len() - 1);
        let thick = crate::elements::element_thickness(&self.mesh, &self.starts);
        let (m, starts, was) = crate::simplify::simplify_elements(&self.mesh, &self.starts, cell_m as f32);
        self.thickness = Some(was.iter().map(|&e| thick[e as usize]).collect());
        // old element -> new
        let mut new_of = vec![u32::MAX; e0];
        for (i, &e) in was.iter().enumerate() {
            new_of[e as usize] = i as u32;
        }
        self.stairs = self.stairs.iter().filter_map(|&s| Some(new_of[s as usize]).filter(|&n| n != u32::MAX)).collect();
        if let Some(sc) = &self.scores {
            self.scores = Some(was.iter().map(|&e| sc[e as usize]).collect());
        }
        (self.mesh, self.starts) = (m, starts);
        self.cell_m = cell_m;
        let (n1, e1) = (self.mesh.f.len(), self.starts.len() - 1);
        log(&format!("print resolution: {n0} -> {n1} triangles ({:.1}%), detail under {} mm merged; {} elements smaller than that left out",
            100.0 * n1 as f64 / n0.max(1) as f64, g(cell_m * 1000.0), e0 - e1));
        rep.insert("simplify".into(), json!({"cell_mm": num(cell_m * 1000.0), "triangles_in": n0, "triangles": n1, "elements_left_out": e0 - e1}));
        Ok(true)
    }

    /// Flat faces merged element by element (pipeline::merge_flat), to a flatness of `tol_m`
    /// (half a micron printed); 0 for none. A mesh merged as finely or finer stays; a finer
    /// tolerance, or none, needs the file read again (Err(NEEDS_RELOAD...)). True when it
    /// merged now.
    pub fn merge_flat(&mut self, tol_m: f64, rep: &mut serde_json::Map<String, serde_json::Value>, log: &mut dyn FnMut(&str)) -> Result<bool, String> {
        if self.merge_tol_m > 0.0 {
            if tol_m < self.merge_tol_m * 0.999 {
                return Err(format!("{NEEDS_RELOAD}flat faces were merged for a coarser print"));
            }
            rep.insert("merge_flat_early".into(), json!({"triangles": self.mesh.f.len(), "reused": true}));
            log("flat faces merged before cleaning: reused (merged on an earlier run)");
            return Ok(false);
        }
        if tol_m <= 0.0 {
            return Ok(false);
        }
        let (m, starts) = super::merge_flat::merge_elements(&self.mesh, &self.starts, super::merge_flat::TOL / tol_m, true, "merge_flat_early", rep, log);
        (self.mesh, self.starts) = (m, starts);
        self.merge_tol_m = tol_m;
        Ok(true)
    }

    /// Visibility scores of the elements in `need` (NaN for the others), computed on first
    /// use and kept; elements needed later are scored then. Every element still blocks the
    /// view of the others, scored or not.
    pub fn scores(&mut self, need: &[bool], log: &mut dyn FnMut(&str)) -> &[f32] {
        let missing: Vec<bool> = match &self.scores {
            None => need.to_vec(),
            Some(sc) => need.iter().zip(sc).map(|(&n, s)| n && s.is_nan()).collect(),
        };
        if missing.iter().any(|&m| m) {
            let b = Bvh::build(&self.mesh);
            let new = visibility_scores(&self.mesh, &b, &self.starts, &missing, 150, 24, self.seed);
            self.scores = Some(match self.scores.take() {
                None => new,
                Some(old) => old.into_iter().zip(new).zip(&missing).map(|((o, n), &m)| if m { n } else { o }).collect(),
            });
        } else {
            log("exterior analysis reused from the previous run");
        }
        self.scores.as_ref().unwrap()
    }
}
