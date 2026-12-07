# revit2print: design notes

The current design, its defaults and why, how it is tested, and what is open. The dated
record of how it got here (what was tried, measured and decided) is in
[docs/HISTORY.md](docs/HISTORY.md); its sections are cited below by title.

## Problem and procedure
Revit STL exports have to print at varying architectural scales: they carry interior walls,
furniture and detail too fine to print, and at scale they outgrow the printer bed. The tool:
1. Cleans: drops what is too thin to print and, optionally, what is not seen from outside
   (stairs and columns stay).
2. Scales to the chosen scale (export units found from the storey height).
3. Splits into the fewest bed-sized pieces, with cuts that cross the fewest elements, by floor
   if asked, packed onto plates, with 3MF projects for OrcaSlicer and Bambu Studio.

## Repository
- `rust/core` the pipeline; `rust/cli` the CLI; `rust/wasm` the browser wrapper;
  `rust/web` the page (Preact, TypeScript, Vite, three.js); `rust/desktop` the desktop app
  (Tauri 2: the same page with the core native). `rust/README.md` has build, run and
  debugging notes.
- CI (`.github/workflows`): `ci.yml` tests on Ubuntu and Windows on every push; `pages.yml`
  deploys the page and `release.yml` builds the CLI and desktop bundles for Windows and Linux,
  both on `v*` tags only.
- `tests/models`: the synthetic test house and two buildings (made by `tests/make_*.py`);
  `tests/models/real/README.md` explains the real-model regression tests.
- The Python version and the old GUIs are in the `legacy` branch (v0.1.0). `_archive/` is
  local scratch (git-ignored), indexed in `_archive/ARTIFACTS.md`.

## Pipeline (core)
One run, `pipeline::run_staged` then `Files::write`:
- Load: binary STL streamed in two passes (bounds, then weld) or a 3MF's first plate;
  vertices welded on a grid (`mesh::Welder`).
- Prepare (`pipeline::Prepared`, cached per file and units): units guessed from the storey
  height or a 1:N in the file name (`units`); Revit elements are connected runs of triangles,
  open runs that close together joined (`elements`); stairs found by evenly spaced treads.
- Simplify to print resolution (`simplify`, on by default): each element's vertices merged
  on a grid of a quarter of the min feature at print scale (25 mm real at 1:250); closed
  elements stay closed, elements never fuse, ones smaller than a cell go. The thin check
  still uses the thickness as exported. A cached model too coarse for a run asks for a
  reload (`NEEDS_RELOAD`). Not for Scale only. With min feature 0 the grid follows a 0.4 mm
  nozzle (0.1 mm printed).
- Merge flat faces (`merge_flat`, on by default, `pipeline/merge_flat.rs`): the finished
  pieces' and cleaned.stl's flat faces filled again from their outline, outline points every
  face only passes straight through left out; a face changes only when its region, 3D area
  and the piece's open edges stay as they were. After every other step, so no decision
  changes. Reference model 46% of the triangles, the 1.5 GB client model 73%. Option
  `merge_flat_early` (off, for testing) merges before cleaning too: cuts can move (HISTORY:
  Simplify at min feature 0; flat faces merged, Tested).
- Clean writes cleaned.stl (the cleaned model at print size), as Scale only writes scaled.stl.
- Threaded WASM: one allocator lock for all threads, so hot loops must not allocate (the
  merge reuses per-thread buffers; HISTORY: the merge in the browser).
- Clean (`pipeline/clean.rs`): too thin at print scale (thinnest of height and plan
  thickness, under min feature) dropped; with Remove interior, the exterior analysis (BVH,
  `visibility`) scores the sky each element sees and keeps those over the threshold, plus
  stairs, columns and, by floor, slabs. Thin elements still block the view, unscored.
- Layout (`pipeline/layout.rs`): plan rotation to the main walls, print scale and placement,
  inside-out elements turned, the pieces estimate, and the cut grid: cuts that cross the
  fewest elements, whole levels where a storey fits the bed.
- Floors (`pipeline/floors.rs`): storey levels from slab faces, cut under the beams by
  default; buildings side by side each get their own; per element, which floor cuts it skips
  (it ends under the slab above) or where it is cut instead (where it meets the floor), never
  overlapping what goes up.
- Cutting (`cut.rs`, `pipeline/cutting.rs`): elements clipped per piece and capped (closed
  means every edge walked both ways); slivers left loose under a cut are dropped by default.
- Piece numbers (`pipeline/piece_labels.rs`, option `piece_labels`, off by default): each
  piece's number (as its part file has it) raised on a covered inside floor or wall, else
  (as set) engraved into its underside or raised outside. Rays against the other pieces
  keep numbers off cut faces and clear of the assembled model; an engraving triangulates the
  face again around the text and keeps the piece closed.
- Plating (`plates.rs`, `pack/`): pieces packed by outline onto plates, optionally turned to
  the pose needing the fewest supports.
- Output (`pipeline/output.rs`, `threemf.rs`, `zip.rs`, `render.rs`): part and plate STLs,
  plate 3MFs and the all-plates project (streamed through the compressor, 36 plates a file:
  slicers crash above), exploded and assembly images, report.json.

## Front ends
- `pipeline::Session` holds a loaded model and its runs' outputs; `Hooks` carry what differs:
  the log, the stop flag, and whether each file is taken as it is made (the browser) or kept
  (the desktop app). The WASM wrapper and the desktop app only adapt it.
- The page: `engine.ts` drives the worker (`worker.ts`, WASM) or, in the desktop app,
  `native.ts` (the same messages over Tauri commands); `state.ts`, `steps.ts` and
  `outputs.ts` are its state, progress and files; `viewer.ts` the 3D view (Original,
  Simplified, Cleaned, Exploded, Plates).
- Browser memory: a page has 4 GB of WASM memory at most, whatever the PC. Kept low by the
  simplification, BVH leaves of 16, 3MFs streamed, every output file moved out of WASM
  memory as it is made, the part STLs sent to the page once, clean_full.stl joined when saved.
  Models over 5M triangles get a notice suggesting the desktop app.
- Crashes: a panic or out-of-memory on a pool thread is written by a hook into shared memory
  (`progress::CRASH`), which the page polls with the progress, so the step ends with the
  message instead of hanging; the desktop app shows a dialog before it closes (release builds
  abort on panic).

## Defaults and why
| Setting | Default | Why (source) |
|---|---|---|
| Interior geometry | kept | split by floor gives floor-plan sections; Remove interior is opt-in (HISTORY: Interior geometry kept by default) |
| Exterior threshold | 0.04 | 0.10 dropped light-well walls and open-frame columns (HISTORY: How it evolved, Tested) |
| Min feature | 0.4 mm | the usual nozzle width (Manual: printer profiles) |
| Brim margin | 2.5 mm | more levels print whole; a warning when pieces come close (HISTORY: 2.5 mm default margin) |
| Floor cut | under the beams | each storey ends in columns and walls (HISTORY: Floor cut under the beams) |
| Floor shape | plane | along the slabs gave the same pieces on every real model (HISTORY: Split by floor: fewer cuts...) |
| Slivers | dropped | pieces keep a flat floor (HISTORY: Slivers dropped by default) |
| Merge flat faces | on | same cuts, pieces and plates; same parts (closed, boxes, area, open edges never added); 46 to 97% of the triangles on the big models (HISTORY 2026-12-07, Tested) |
| Merge before cleaning too | off | for testing: cut positions can move (HISTORY 2026-12-07) |
| Simplify | on | same pieces and plates on every real model; on big models a third to half the memory, 2.5 to 3x faster (HISTORY: Lighter runs for weaker PCs, Tested) |
| Max pieces | 5000 | a wrong scale or units would otherwise run for minutes (Inferred) |

## Testing
- `cargo test --release --workspace --exclude r2p-wasm`: unit tests, the pipeline on the test
  house and two buildings, the floor joints (synthetic frame), the session.
  `R2P_REAL_MODELS=DIR` adds the real models (test house, d8, ESTRUCTURAL, the reference
  model) with their regression checks: no overlapping pieces, volume kept, pieces fit.
- Changes to cleaning or splitting are compared before and after on every real model and
  config (`_archive/compare/run.sh`, `table.py`), with renders.
- Heavy runs (headless Chrome on 30M-triangle models, big CLI runs) go under a memory cap
  (`systemd-run --user --scope -p MemoryMax=...`), one at a time: an uncapped one once got
  the whole session killed.
- The page in headless Chrome through the DevTools protocol (scripts in `_archive`); the
  desktop app with `R2P_SELFTEST=desktop/selftest.js`.

## Status (2026-12-06)
- v0.4.0: piece numbers on the pieces. v0.3.2: storey floors under 15% found. v0.3.1: tall
  towers no longer read as feet. v0.3.0: the browser memory work, the lighter runs, crash
  reporting, the Simplified tab and the code reorganization.
- The desktop app is tested by its self-test on Linux; not yet by hand on Windows. Piece
  numbers not yet checked in OrcaSlicer by hand.

## Open items
- Load peak: reading a 30M-triangle STL still takes 1.1 GB of WASM memory before the
  simplification; merging while welding would lower it.
- With Remove interior on a simplified model, elements right at the threshold can flip (the
  reference model kept 774 instead of 757).
- A thin curved element can cut with a small gap (0.1 mm3 on one client model); the cut
  check warns and slicers repair it.
- Ideas: alignment pins on cut faces; a true local-thickness test; per-plate print time from
  a slicer CLI; avoiding thin strip pieces; Revit material colours (STL attribute bytes);
  plate poses scored by support volume.
