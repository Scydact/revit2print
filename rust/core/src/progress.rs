//! Progress of the running step, for progress bars. Plain atomics in a fixed place: the
//! browser page reads them straight from the shared WASM memory (threaded build) while the
//! pipeline runs, so the bars move even while every thread is busy. Native front ends can read
//! them from another thread with `get`.

use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

/// Steps, as the page names them.
pub const ANALYSE: u32 = 1;
pub const CLEAN: u32 = 2;
pub const PLAN: u32 = 3;
pub const CUT: u32 = 4;
pub const PLATES: u32 = 5;
pub const FILES: u32 = 6;

/// [step, done, total, generation]: generation changes with every `start`.
#[repr(C)]
pub struct Progress([AtomicU32; 4]);

pub static PROGRESS: Progress = Progress([AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0)]);

/// A step begins with `total` units of work (elements, layouts, files...).
pub fn start(step: u32, total: usize) {
    let p = &PROGRESS.0;
    p[1].store(0, Relaxed);
    p[2].store(total.min(u32::MAX as usize) as u32, Relaxed);
    p[0].store(step, Relaxed);
    p[3].fetch_add(1, Relaxed);
}

/// `n` more units done (from any thread).
pub fn add(n: usize) {
    PROGRESS.0[1].fetch_add(n as u32, Relaxed);
}

/// (step, done, total).
pub fn get() -> (u32, u32, u32) {
    let p = &PROGRESS.0;
    (p[0].load(Relaxed), p[1].load(Relaxed), p[2].load(Relaxed))
}

/// Address of the four counters (u32 each), for a reader of the WASM memory.
pub fn address() -> usize {
    &PROGRESS as *const Progress as usize
}
