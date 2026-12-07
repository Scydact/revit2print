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
pub const SIMPLIFY: u32 = 7;
/// flat faces merged before cleaning (option merge_flat_early)
pub const MERGE_EARLY: u32 = 8;
/// flat faces merged in the finished pieces
pub const MERGE: u32 = 9;
/// cleaned.stl (Clean)
pub const EXPORT: u32 = 10;
/// loading: elements found (triangles), stairs found (elements)
pub const ELEMENTS: u32 = 11;
pub const STAIRS: u32 = 12;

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

/// A crash on any thread, for a reader of the WASM memory: [state, length, message bytes].
/// In the browser a panic on a pool thread kills only that thread while the one waiting for
/// it hangs, so nothing reaches the page; the page reads this while it polls the progress.
/// State: 0 none, 1 panic, 2 out of memory.
#[repr(C)]
pub struct Crash {
    state: AtomicU32,
    len: AtomicU32,
    msg: [std::sync::atomic::AtomicU8; 500],
}

#[allow(clippy::declare_interior_mutable_const)]
const ZERO: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
pub static CRASH: Crash = Crash { state: AtomicU32::new(0), len: AtomicU32::new(0), msg: [ZERO; 500] };
static CLAIM: AtomicU32 = AtomicU32::new(0);

/// Records the first crash (`state` 1 panic, 2 out of memory) without allocating.
pub fn crashed(state: u32, parts: &[&[u8]]) {
    use std::sync::atomic::Ordering::Release;
    if CLAIM.swap(1, Relaxed) != 0 {
        return;
    }
    let mut n = 0;
    for b in parts.iter().flat_map(|p| p.iter()) {
        if n == CRASH.msg.len() {
            break;
        }
        CRASH.msg[n].store(*b, Relaxed);
        n += 1;
    }
    CRASH.len.store(n as u32, Relaxed);
    CRASH.state.store(state, Release);
}

/// Address of the crash record, for a reader of the WASM memory.
pub fn crash_address() -> usize {
    &CRASH as *const Crash as usize
}
