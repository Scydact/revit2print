//! revit2print core: STL stream parse, weld, Revit element split, units,
//! BVH + exterior visibility, stairs, thin filter (clean), scale, cut
//! planning, plane cut + cap, plate packing, images, report (pipeline).

pub mod bvh;
pub mod cut;
pub mod elements;
pub mod geom;
pub mod mesh;
pub mod options;
pub mod orient;
pub mod pack;
pub mod pipeline;
pub mod plates;
pub mod progress;
pub mod read3mf;
pub mod printers;
pub mod render;
pub mod simplify;
pub mod sliver;
pub mod split;
pub mod stl;
pub mod threemf;
pub mod units;
pub mod visibility;
pub mod zip;

pub use bvh::Bvh;
pub use elements::{find_stairs, split_elements, thin_elements};
pub use mesh::{Mesh, Welder};
pub use units::{detect_units, guess_units, Guess};
pub use stl::{Bounds, StlReader, StlStream};
pub use visibility::visibility_scores;
/// Re-exported so front ends build option values without their own dependency.
pub use serde_json;

/// A triangle: three corners, x y z.
pub type Tri = [[f32; 3]; 3];

pub const UNITS: [(&str, f64); 5] = [("m", 1.0), ("mm", 0.001), ("cm", 0.01), ("ft", 0.3048), ("in", 0.0254)];

/// Python "%.{prec}g" formatting.
pub fn fmt_g(x: f64, prec: usize) -> String {
    if x == 0.0 || !x.is_finite() {
        return format!("{x}");
    }
    let e = format!("{:.*e}", prec - 1, x);
    let (mant, exp) = e.split_once('e').unwrap();
    let exp: i32 = exp.parse().unwrap();
    let strip = |s: &str| if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s.to_string() };
    if exp < -4 || exp >= prec as i32 {
        format!("{}e{}{:02}", strip(mant), if exp < 0 { '-' } else { '+' }, exp.abs())
    } else {
        strip(&format!("{:.*}", (prec as i32 - 1 - exp).max(0) as usize, x))
    }
}

pub fn unit_factor(u: &str) -> Option<f64> {
    UNITS.iter().find(|(n, _)| *n == u).map(|(_, f)| *f)
}

#[cfg(test)]
mod tests {
    #[test]
    fn g_format() {
        assert_eq!(super::fmt_g(3.001, 3), "3");
        assert_eq!(super::fmt_g(2998.6, 3), "3e+03");
        assert_eq!(super::fmt_g(9.84, 3), "9.84");
        assert_eq!(super::fmt_g(0.000123, 2), "0.00012");
    }
}
