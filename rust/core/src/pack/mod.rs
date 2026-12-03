//! Plate packing: which plate each piece goes on and where. Three packers, one placement
//! type:
//! - `shelf`: piece boxes in rows, largest first (plain runs, and the layout estimate);
//! - `by_height`: max-rects, tallest first, so similar heights share a plate (plate
//!   optimisation);
//! - `outline`: each piece's shadow from above as a 1 mm bitmap, quarter turns allowed;
//!   pieces use the empty parts of L shapes, courtyards and turned levels. The pipeline
//!   uses it when it needs fewer plates than the boxes.

mod height;
mod outline;
mod shelf;

pub use height::by_height;
pub use outline::{number_gaps, outline, outline_orders, quarter, shadow, Order, CELL};
pub use shelf::shelf;

/// Gap between pieces on a plate, mm.
pub const GAP: f64 = 5.0;

/// Placement of one piece on a plate: its box's min corner, and whether it is turned 90
/// degrees in plan.
#[derive(Clone, Copy, Debug)]
pub struct Place {
    pub piece: usize,
    pub x: f64,
    pub y: f64,
    pub rot: bool,
}
