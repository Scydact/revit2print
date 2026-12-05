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
        Ok(Prepared { mesh: m, starts, stairs, scores: None, units_opt: units_opt.to_string(), from_opt, unit, why, from_scale, factor, seed })
    }

    /// Redo the analysis for another units or file-scale choice (mesh is scaled back to export units first).
    pub fn change_units(self, units_opt: &str, from_opt: f64, name: &str, log: &mut dyn FnMut(&str)) -> Result<Prepared, String> {
        let mut m = self.mesh;
        m.scale((1.0 / self.factor) as f32);
        log("export units or file scale changed: redoing the analysis");
        Prepared::new(m, units_opt, from_opt, name, self.seed, log)
    }

    /// Visibility scores, computed on first use and kept.
    pub fn scores(&mut self, log: &mut dyn FnMut(&str)) -> &[f32] {
        if self.scores.is_none() {
            let b = Bvh::build(&self.mesh);
            self.scores = Some(visibility_scores(&self.mesh, &b, &self.starts, 150, 24, self.seed));
        } else {
            log("exterior analysis reused from the previous run");
        }
        self.scores.as_ref().unwrap()
    }
}
