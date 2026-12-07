# revit2print: development history

The session notes from 2026-12-01 on, as written at the time: what was tried, measured and
decided, and why. Later sections supersede earlier ones where they disagree; the current
design is summarised in [NOTES.md](../NOTES.md).

## Repository layout (2026-12-01, prepared for GitHub)
- `rust/` main implementation (CLI, WASM web app, Tauri desktop app since 2026-12-05),
  `tests/models/` test house STL (used by `rust/core/tests/pipeline.rs`), `docs/images/` screenshots.
- `.github/workflows/`: `pages.yml` builds both WASM variants and deploys `rust/web` to GitHub Pages
  (Settings > Pages > Source: GitHub Actions, once); `ci.yml` tests on Ubuntu and Windows;
  `release.yml` attaches Windows/Linux CLI and desktop app bundles to a Release on `v*` tags or a manual
  run with a tag name; `ci.yml` also uploads both builds as artifacts on every push (30 days).
  Free on public repos (standard runners). Inferred until the first run on GitHub.
- Threads on Pages: `rust/web/coi-sw.js` service worker adds COOP/COEP; the page registers it and
  reloads once. Replaced 2026-12-03 by coi-serviceworker 0.1.7 (MIT, as in kakudai): the old
  check `!navigator.serviceWorker.controller` never reloaded on a first visit, because
  clients.claim() gives the page a controller at once while the document was loaded without
  the headers, so a first visit ran single-threaded. Seen on the live site in a fresh state. Tested on a plain static server without headers: isolated, 24 threads, full run. Tested.
- `_archive/` (git-ignored, local only): former `artifacts/` (reference outputs, early images, legacy
  scripts), debug helpers that hardcode the reference model, stray Orca logs. Paths below that start
  with `artifacts/` or `tools/` now live there, except the Python tools (`python/tools/`, now in the `legacy` branch).


## Desktop app in Tauri, legacy moved out (2026-12-05)
- The egui GUI had fallen behind the web page (3D view, plates view, Files tab, Guide...).
  Replaced by `rust/desktop`: Tauri 2 showing the same web page, the core running natively
  (all threads, no WASM memory cap). Chosen over plain wry for the bundler (MSI/NSIS, AppImage,
  deb), dialogs and the IPC layer. Inferred: WebView2 on Windows, WebKitGTK 4.1 on Linux.
- `web/src/native.ts` emulates worker.ts's messages through Tauri commands, so engine.ts and the
  components are shared. STLs open by path (dialog or drop); `<a download>` clicks and the file
  input are redirected to native dialogs, so no component needed changes.
- The Python version, Tkinter GUI, egui GUI and compare scripts were removed from main's tree;
  they are in the `legacy` branch (pushed at v0.1.0, 15150a5).
- Icons are placeholders (logo coming from the designer).
- Tested, the reference model (12.4M triangles, defaults: 1:100, Bambu P1S), core times from the
  log, this machine (24 threads):

  | Step | Native (app) | WASM, Chromium | WASM, in the app's WebKitGTK |
  |---|---|---|---|
  | Load (read, weld, prepare) | 2.1 s | 3.2 s | 7.2 s (8 threads) |
  | Clean | 2.6 s | 3.2 to 3.8 s | 3.5 s |
  | Clean and split, to the pieces | 5.0 s | 6.1 s | |
  | Clean and split, with every file | about 5 s more, hidden by the view (below) | 10.2 to 11.4 s | |
  | Scale only | 1.3 s | | |
  | Cancel during a split | stops in 0.9 s | | |

  WebKit reports 8 cores (hardwareConcurrency), so WASM there gets 8 threads; native uses all.
- Tested, where the app's time went (and fixes):
  - One IPC response of 200 MB: 59 MB/s with the page blocked 3 s; in 4 MB chunks 528 MB/s,
    blocked at most 0.02 s. Meshes and files now come in chunks: the split went 37 s to 17 s.
  - Scale only sent all 12.4M triangles to the 3D view and froze the page (web too): it now
    sends the display mesh (`mesh::VIEW_MAX_TRIS`, as on load).
  - three.js `EdgesGeometry` (the sharp-edge outlines) took 11.8 s on the cleaned model (5M
    triangles) in WebKitGTK, blocking the page after each Clean, and about 12 s for the pieces
    after a split; same page code in any browser with WebGL (the Chromium pane used for the WASM
    column has no WebGL, so it never built the view). Replaced by `web/src/edges.ts` (numeric
    corner hash, per-vertex edge buckets): same edges (Tested against EdgesGeometry on the test
    house, two bunnies and a 1.3M-triangle model: same counts), 13 to 18 times faster.
- Tested, the app end to end on the reference model after these fixes (from the click, 3D view
  built): load 2.2 s, Clean 2.9 s (was 13.5 s), Clean and split 9.9 s with every file (was 37 s;
  pieces in 3D at 5.1 s), Scale only 1.3 s, Cancel stops in 0.9 s.

## Problem
Recurring: Revit STL exports must be printed at varying architectural scales.
Exports include interior walls, furniture and fine detail that hurt print
reliability, and at scale they often exceed the printer bed.

## Procedure (agreed)
1. Clean: keep external faces only.
2. Scale to the chosen architectural scale (units auto-detected).
3. Split to standard bed sizes, minimising pieces and print time.

## How it evolved (what failed and why)
- trimesh `split()` + vertex weld: one giant body, because Revit joined walls
  share vertices. Fix: split welded components again at file-order runs
  (Revit writes each element contiguously). 4,452 to 5,972 elements on the reference model.
- Manifold-edge connectivity: shattered into 3.4M pieces (Revit meshes share no
  edges even inside one element). Abandoned.
- Visibility "any ray escapes": kept furniture seen through windows. Fix: average
  open-sky fraction per element.
- Threshold 0.10 dropped light-well walls and open-frame interior columns
  (slabs would float). 0.04 keeps them and still removes partitions. Tested.
- Stairs were removed as interior. Fix: detector for 8+ evenly spaced tread
  levels over 1.5 m; always kept. Railings (2 cm balusters) left out on purpose.
- Memory: VM has 3 GB. float32 storage and chunked normals keep peak about 2.4 GB.
- `zip` CLI fails in the device folder because deletes are blocked; use Python zipfile.

## Reference results (reference model)
The reference model is a private Revit export of a 7-storey masonry building (622 MB binary
STL); it is not part of this repository.
- 12.4M tris, metres, 43.9 x 20.1 x 19.3 m, 7 levels of 3.00 m. Tested.
- 1:75 on Bambu (256 cube, 5 mm margin): 585 x 268 x 257 mm, 12 pieces on 7 plates,
  z cut at a slab (9.0 m), 1.0M tris out, 36 s. Tested.
- Pieces by scale: 1:50 16, 1:75 12, 1:100 2, 1:200 1. Tested.
- Two 42 mm Y strips carry balconies and cantilevers: need supports. Inferred.

## Status
- Rust port (2026-12-01): CLI, desktop GUI and web page done and tested on Linux; see
  section "Rust port". Python version kept as the reference.
- Core CLI: done, tested on synthetic house and reference model.
- GUI (Tkinter): done, tested under Xvfb on Linux (dry run, run, log, map).
  Not yet tested on real Windows.
- Windows exe: `build_exe_windows.bat` written, not yet run (needs Windows; PyInstaller
  cannot cross-compile). Hidden imports may need tuning (trimesh lazy imports).
- Skill: `skill/revit2print/SKILL.md` written; not yet saved to the account.
- Exploded view (2026-12-01): `render_exploded()` in the core writes `exploded.png` on every
  run (`--no-exploded` to skip); GUI has a checkbox and an "Exploded view" button.
  Piece labels on by default (`--no-labels`, GUI checkbox). Embree
  ray casting when embreex is installed, else a numpy z-buffer (test house: 0.7 s vs 4.3 s).
  Reference model 1:75 adds about 2 s. Tested (GUI driven with a hidden window; layout not
  checked visually). `docs_gui_screenshot.png` predates the new button.

## Open items / ideas
- Rust: test rust/dist/windows/*.exe on a Windows PC; deploy the web page.
- Test GUI and exe build on Windows; check embreex wheel availability for the
  Python version used (fallback ray engine is much slower).
- Optional alignment pins/dowel holes on cut faces.
- Better thin-feature test (true local thickness instead of bounding box).
- Smarter plate packing (rectpack) and per-plate print-time estimate via slicer CLI
  (OrcaSlicer/PrusaSlicer `--export-gcode` then parse estimated time).
- Option to avoid thin strip pieces (balance cuts vs crossing cost).
- Use Revit material colours (STL attribute bytes, RGB555) to classify elements.

## Planning question (not executed): static web app, client-side only
Feasible; moderate effort. Inferred assessment:
- Parsing binary STL, welding, component split, units, thin filter, cut planning,
  plate packing: straightforward in plain JS/TypedArrays. Easy.
- Visibility ray casting: needs a BVH. `three-mesh-bvh` (JS) handles millions of
  triangles; run in Web Workers for parallelism. Medium.
- Plane cut with capping: JS options exist (manifold-3d compiled to WASM does
  robust booleans/splits). Medium.
- Memory: a 622 MB STL in browser tab is risky (tab limits around 2 to 4 GB); stream
  parse and store float32/Uint32 only. Large files are the main risk.
- Alternative fast path: Pyodide (Python in WASM) running this code as is. numpy,
  scipy, shapely available; trimesh pure-Python ok; embreex NOT available, so
  ray casting would be very slow. Fine for small models, not for 12M tris.
- Output: generate STLs and a ZIP in-browser (JSZip / fflate), download.
- Recommended: native JS + three-mesh-bvh + manifold-3d WASM, workers. Rough size:
  1 to 2 weeks of focused work for parity. Inferred.

## Rust/WASM spike (2026-12-01)
Goal: check whether the CLEAN step (the expensive part) holds up in a browser at
12M triangles before porting the rest. Code in `rust/` (see `rust/README.md`).
Machine: laptop, 24 threads, 31 GB, Linux; browser = Claude desktop built-in (Chromium).

What was ported: streaming binary STL parse (two passes, 16 MB chunks), quantised
weld (same keys as `weld()`), element split (union-find + file-order runs), unit
detection, stairs detector, binned-SAH BVH with any-hit rays, per-element
visibility (150 samples x 24 rays, same scoring), thin filter, clean STL writer.
Not ported: scale/rotate, cut planning, plane cut + cap, plate packing, assembly PNG.

Agreement with Python on the reference model, 1:75, threshold 0.04. Tested.
- Elements 6116, vertices 6,155,282, face ranges: identical.
- Units, stairs (6) and thin set (1959): identical.
- Visibility score correlation 0.990, mean abs diff 0.010. 20 of 6116 keep
  decisions differ (99.67% agree), all with scores 0.017 to 0.076, near the threshold.
- Rust vs Rust with another seed gives the same picture (corr 0.990, 20 differ),
  so the gap is sampling noise, not a port error. Kept 782 (Rust) vs 786 (Python).
- Synthetic test house (mm, 1:50): everything identical, 17 kept, 744 tris.
- Native, single-thread WASM and threaded WASM give identical results (seeded per element).

Timings, reference model (12.4M tris). Tested.
| Run | Total | BVH build | Rays | Peak memory |
|---|---|---|---|---|
| Python + embreex (this machine) | 34.4 s | n/a | 16.8 s | 2.7 GB RSS |
| Rust native, 1 thread | 23.5 s | 15.6 s | 6.5 s | 1.34 GB RSS |
| Rust native, 4 threads | 8.2 s | 4.8 s | 1.8 s | 1.46 GB RSS |
| Rust native, 24 threads | 5.3 s | 3.0 s | 0.6 s | 1.78 GB RSS |
| WASM single thread (Chromium) | 40.2 s | 24.4 s | 13.3 s | 1.76 GB wasm memory |
| WASM 24 threads (Chromium) | 8.4 s | 4.4 s | 1.2 s | 1.75 GB wasm memory |
Parse + weld + split is about 2 s in all cases. The File input path (file.slice)
was also run: 7.3 s threaded.

Findings
- The browser path works at full size: 622 MB STL, 1.75 GB wasm memory, well under
  the 4 GB wasm32 limit. Tested. Tabs on 8 GB machines may still struggle. Inferred.
- BVH build dominates, not ray casting. A first serial build took 17.6 s natively;
  partitioning boxes in place plus parallel subtrees brought it to 3.0 s. Single-thread
  build is still 15 to 24 s; computing child bounds from the SAH bins (skip the extra
  bounds pass) and dropping the item array before writing leaf triangles would cut
  time and about 350 MB. Inferred.
- Threads need cross-origin isolation (COOP/COEP headers). `rust/serve_coi.py` does it
  locally. GitHub Pages cannot set headers: use the `coi-serviceworker` shim, or host
  on Netlify / Cloudflare Pages with a `_headers` file. Without isolation the page
  falls back to the single-thread build (about 40 s here). Tested (fallback), Inferred (hosting).
- Nightly gotcha: `+atomics` alone no longer makes shared memory; the linker needs
  `--shared-memory --import-memory` and the TLS exports (`rust/build_wasm.sh`). Tested.
- WASM bundle is about 0.3 MB per variant. Tested.

Recommendation: port the rest to Rust. Inferred.
- The risky part (12M-triangle visibility in a tab) is proven and is faster than the
  Python tool on the same machine even single-threaded natively.
- Remaining steps are lighter: scale/rotate and cut planning are array work; plate
  packing is small. Plane cut + cap is the main effort: axis-aligned planes only, cut
  only the elements a plane crosses (few by design), cap by tracing the section loops
  and triangulating (earcut). Non-watertight elements keep the current fallback (no cap).
- The same crate also gives a single static Windows exe (`r2p-clean.exe` style CLI,
  GUI later), which removes the PyInstaller / embreex issues in the open items.
- Rough effort for parity in browser and CLI: 1.5 to 2 weeks. Inferred.

## Rust port (2026-12-01)
Everything in `revit2print.py` and the Tkinter GUI now also exists in Rust (`rust/`,
see `rust/README.md`): CLI `revit2print` with the same options and output folder,
desktop GUI `revit2print-gui` (egui), and the static web page (full pipeline, ZIP download).
The Python version is kept as the reference.

What changed in the port
- Plane cut + cap is new code (`core/src/cut.rs`), not trimesh: crossing points keyed by
  edge so pieces stay topologically closed, cap outlines chained by vertex id, earcut with
  holes. Elements that are not closed are cut without caps (same rule as Python).
- New `cut_check` in report.json and the log: volume of every capped element is compared
  before and after cutting, and each cut piece is tested for closure.
- Images drawn by an own rasteriser (z-buffer, flat shading, 8x8 bitmap font); same layout,
  colours and labels as Python.
- ASCII STL supported by a streaming parser (Python used trimesh).
- GUI: drag and drop an STL onto the window; image viewer inside the app.

Comparison on the reference model, 1:75, Bambu bed. Tested.
- Identical: units, element split, stairs, thin set, model size 585.3 x 268.2 x 257.3 mm,
  pieces per scale, cuts (x 244 / 456, y 226, z 124 mm), 12 pieces, 7 plates, plate per
  piece, part bounds (max diff 0.000 mm).
- Differs by sampling noise only: 782 vs 786 elements kept, 100 vs 99 elements cut,
  974,043 vs 1,019,298 triangles in clean_full.stl.
- Cut check: 94 closed elements capped, total volume kept within 0.0003%; 4 of the cut
  pieces fail the strict closed test (sliver gaps, no volume lost); 6 open elements cut
  without caps. Per-part volumes are not comparable to Python because whole parts are
  open, overlapping Revit meshes in both versions.
- Synthetic test house (mm, 1:50): report and every part identical to Python (triangle
  counts and volumes).

Timings, full pipeline, reference model, this machine (24 threads). Tested.
| Run | Total | Peak memory |
|---|---|---|
| Python `revit2print.py` | 38.4 s | 2.8 GB RSS |
| Rust CLI | 5.2 s | 1.75 GB RSS |
| Browser, 24 threads (Chromium) | 9.1 s | 1.7 GB wasm |
Output ZIP from the browser: 146 MB (stored, not compressed).

GUI: tested on a Linux KDE Wayland desktop through the R2P_AUTORUN screenshot hook
(check, run, assembly map, exploded view). Screenshot: `docs_gui_rust.png`. Tested.
Windows: built (see below), not yet run on Windows. Inferred to work: eframe, rfd and the core are cross-platform.

Reuse between runs (2026-12-01, asked by the owner). Tested.
- The scale-independent part (read, weld, units, elements, stairs, visibility scores) is a
  cached `Prepared` analysis. Scale, bed, margin, threshold and min feature only drive the
  fast steps after it. Changing export units redoes the analysis (ray offset is in metres).
- Web page: cached per file (name, size, modified time) in the worker. Reference model:
  Check 8.7 s, then Run at 1:75 0.7 s, Run at 1:100 0.6 s, Check with threshold 0.08 0.25 s.
  Same output as an uncached run (identical ZIP size). Wasm memory stays about 1.8 GB.
- Desktop GUI: same cache (path, size, mtime). Check 4.6 s, then Run 0.4 s.
- Web live preview: picking a file starts the analysis (Check) right away; after that every
  change of scale, bed, margin, threshold, min feature, keep interior or rotation re-plans in
  about 0.25 s (debounced) and updates size, cuts and pieces per scale. A ZIP from an earlier
  Run stays but is flagged as outdated when settings differ. Units changes ask for a Check.
- Help hints: every option has a hint (inline on the web page, hover tooltip in the GUI).
- Windows: exe files cross-compiled with MinGW-w64 (`rust/build_windows.sh`, output in
  `rust/dist/windows/`): revit2print.exe 1 MB, revit2print-gui.exe 12.7 MB, only Windows
  system DLLs imported. Not yet run on a real Windows PC.

3MF export (2026-12-01). Tested in OrcaSlicer 2.5.3 (flatpak CLI).
- `plates/plate_NN.3mf`: plain 3MF core spec, one per plate, pieces placed on the bed. Orca loads
  them; capped pieces report manifold.
- `all_plates_orca_bambu.3mf`: Bambu/Orca project layout copied from a file Orca wrote itself
  (production-extension object files, `Metadata/model_settings.config` with one `<plate>` per bed,
  plate grid pitch 1.2 x bed, ceil(sqrt(n)) columns, rows towards -Y). Reference model 1:75 Bambu:
  Orca sliced all 7 plates and every plate held exactly the pieces of report.json.
- No printer settings are embedded, so Orca/Bambu keep the selected printer; it must have the
  same bed as chosen in revit2print, or the plates will not line up. Inferred.
- Skirts: the 5 mm brim margin is smaller than Orca's default skirt for a piece that fills the bed
  (G-code reached -2.2 mm). Bambu X1C system profiles use no skirt. Raise the margin if a skirt
  or brim is used. Tested.
- Bambu Studio fix (2026-12-01): Bambu applies the plates in model_settings.config only when the
  file has Metadata/project_settings.config (Plater::load_files: load_config is false when
  the config is empty, then reload_all_objects() puts everything on the one existing plate). The
  user saw all pieces overflowing plate 1. The file now carries a small config that only names
  system presets: 256 mm bed -> "Bambu Lab P1S 0.4 nozzle", "0.20mm Standard @BBL X1C",
  "Bambu PLA Basic @BBL P1S 0.4 nozzle"; 180 mm -> A1 mini presets. Bambu and Orca both take all
  unlisted values from the named system preset (ignore_settings_list makes the different-keys
  set non-empty, so update_non_diff_values_to_base_config runs). Same names exist in Orca.
  Tested in Bambu Studio 2.9.2 (flatpak) GUI: test house with --printer "Bambu Lab P1S" opened
  as 8 plates, one piece each, all inside the beds, P1S + PLA Basic + 0.20mm Standard selected,
  cutter corner left free. The
  Bambu and Orca CLIs need a full config and cannot check this (Bambu CLI segfaults on missing
  nozzle_diameter / printable_height). Other beds: no config, Orca still loads the plates.
- ZIP writer gained deflate (miniz_oxide); 3MF files are about 6x smaller than the STLs.

Known gaps / next
- BVH build is the single-thread bottleneck (see spike section).
- ZIP is not compressed; deflate (miniz_oxide) would roughly halve it.

## Split by floor (2026-12-01)

Option `--floors N` (GUI and web: "Split by floor"), `--floor-cut under|top`, report key `floors`.
Rust only; the Python reference is not updated.

- Levels: coplanar horizontal faces grouped within 5 cm real; a level needs 15% of the plan
  footprint (same idea as unit detection). Up levels are slab tops; the underside is the
  closest down level up to 1.2 m below. Found on the whole model, before cleaning.
- The exterior-only clean drops floor slabs enclosed by walls (test house: 2 of 4), so in
  floor mode elements with 5% of the footprint as upward faces on a slab top are kept. Tested.
- `under` (default): cut at each slab underside except the ground slab, so each piece stands on
  its own slab (prints without supports) and lifting a floor shows the storey below. The roof
  slab gets a cut too (the roof lifts off). `top`: cut at slab tops; skipped when less than
  1.5 m real is above (roof with parapet).
- Every N: keeps every Nth floor cut from the bottom. A storey stack taller than the bed gets
  extra fewest-crossing z cuts inside it. X/Y cuts stay one grid for all floors.
- Clip now skips planes within 0.05 mm of an element's bounds (same tolerance as the cell
  assignment), so walls ending on a cut plane are not sliced into slivers. Default runs
  unchanged (reference 1:75: same cuts, 12 pieces).
- Keep interior + floors = floor-plan cross-sections. Keep interior only skips the exterior
  visibility test; stairs and the min-feature (too thin) filter still apply. Reference 1:75
  every floor with interior: 1740 elements kept (4376 too thin dropped), 5.4M triangles,
  623 capped, 0 cut pieces not closed, 40 pieces on 22 plates, 22 s, 1.1 GB. Tested.
  GUI and web show the option next to split by floor (was under Advanced).
- Test house 1:50: cuts z 64/124/184 (under) or 68/128 (top), 8 pieces, all cut pieces closed.
  Reference model 1:75, every floor: 7 slabs, cuts every 40 mm (3.00 m), 40 pieces on 20 plates,
  332 capped elements, 0 cut pieces not closed; every 2 floors: 22 pieces on 11 plates. Tested.

## Real printers and saved settings (2026-12-01)

- Printer table from OrcaSlicer v2.5.3 profiles (sparse clone of resources/profiles machine
  JSONs, inheritance resolved by rust/tools/gen_printers.py): 408 models from 71 vendors, the
  0.4 mm nozzle variant of each. Stored as rust/core/src/printers.json (91 KB), embedded in
  the core with include_str!. Tested.
- Usable bed per printer: printable_area bounding box; round (delta) beds use the inscribed
  square; a bed_exclude_area removes the edge strip that costs the least area. P1S/X1/P1P:
  18 x 28 mm cutter corner -> 238 x 256, origin x 18; printable height 250 (not 256). Tested.
- Pieces are placed at the usable origin (+ margin) in plate STL/3MF and in the project 3MF.
  The plate grid uses the full printable_area size, as Orca does. Inferred from Orca source.
- Bambu Studio 2.9.2 (segfault) and OrcaSlicer 2.5.3 (assert: plate index out of range) crash on a
  project with more than 36 plates (Tested: 36 opens, 37 crashes). Over 36 plates the project is
  written as all_plates_orca_bambu_01-36.3mf, _37-72, ...; plate names keep the global number.
- all_plates_orca_bambu.3mf only for a real printer. Its project config names the machine,
  default process and default filament (fallback "Generic PLA @System"), plus nozzle,
  printable_area and printable_height in case the slicer lacks the preset. Generic beds
  (old --bed presets, custom WxDxH) write only plates/plate_NN.3mf.
- Web: printer picker grouped by vendor (printers.json fetched), all options saved in
  localStorage (key revit2print-settings-v1), Reset settings button. Tested in the browser
  pane: run with P1S (bed 238 x 256 x 250, 12 pieces at 1:75), change, reload, reset.
- Desktop: vendor + model pickers, options saved to ~/.config/revit2print/settings.json
  (%APPDATA% on Windows) whenever they change, Reset settings button. Unit tested; the window
  itself not seen (screen locked).
- CLI: --printer NAME (exact preset or model, or a text matching one), --list-printers [text].
  Default stays the generic 256 bed.

## Mesh errors in Orca (2026-12-01)

Checked with OrcaSlicer 2.5.3 CLI (`--info` per part: manifold / open_edges; `--slice 0` on the
all-plates file with a full config injected) and an edge-topology script. Reference model 1:75 P1S.

- Open edges (Orca: "manifold = no", 4 of 12 parts, 24 open edges each): six beams were closed
  but each had one edge shared by 4 triangles (two boxes touching along an edge), so the
  watertight test (every edge used exactly twice) skipped their caps. Caps now use is_closed()
  (every edge walked as often each way): 118 of 118 cut elements capped, 0 open edges, all 12
  parts manifold in Orca. Tested.
- Zero-area triangles (12,934 in the floors + interior run, all on cut planes): vertices within
  ~1e-9 mm of a cut plane got a crossing point on top of them. Clip now treats |d| < 1e-5 mm as
  on the plane. 0 degenerate triangles in default, floors, and floors + interior runs; all 40
  floors + interior parts manifold in Orca. Tested.
- Scale sweep, first pass: clean except floor mode at 1:150 (13 parts, 470 open edges) and
  1:50 (3 parts). Fixed (2026-12-02) with four changes in cut.rs / pipeline.rs:
  1. Faces lying exactly on a cut plane (slab undersides at floor cuts, step faces) were kept
     on both sides; on the side without material they formed a double sheet with the cap,
     which the next cut tore open. Now kept only when they face out of the kept side.
  2. Cap outline = per-triangle crossing segments (as before; keeps two shells that share
     cut points apart) + edges between original on-plane vertices that the kept faces leave
     open (net count). A pure net count over all edges merged touching shells (broke 1:100);
     a neighbour rule broke stacked blocks touching on the plane.
  3. Loops are chained by the sharpest left turn where several outline edges meet.
  4. Closed elements with negative volume (exported inside out: 19 at 1:50, 48 with interior)
     are flipped before cutting; their outlines read as holes, so they got no cap. Slicers
     also report such elements as reversed faces. report.json: inside_out_fixed.
  Snap tolerance for on-plane vertices raised from 1e-5 to 1e-3 mm (f32 noise reached
  1.5e-5 mm at 1:50). Corpus check: 12,066 cut pieces from 18 scale/mode combinations, all
  closed (was 74 open). Debug tools (corpus.rs replaying R2P_CORPUS dumps, corpus1.rs,
  clipdbg.rs) were removed in the 2026-12-03 cleanup; local copies in _archive/. Tested.
- Left as is: edges shared by 4 triangles where separate Revit elements touch (about 51k in
  the default run). Orca accepts them (manifold = yes) and slices them; removing them would
  need a boolean union of the elements per piece.
- Slicing warnings (all plates slice; default and floor mode): only "floating regions" and
  "floating cantilever" (beams, lintels over openings, balconies, eaves). Fix in the slicer:
  enable supports (tree supports work well). Floor mode does not remove them (beams hang
  under the next slab). Tested.

## Scale 1:1 and already-scaled files (2026-12-03)
- 1:1 was accepted, but a Run at 1:1 on the test house planned 30,175 pieces on 23,534 plates,
  ran about 70 s and the WASM trapped (out of memory) building the ZIP. The page had no worker
  onerror and no cancel, so a crashed or hung worker left Check and Run disabled. Tested.
- Fix: a run whose estimated piece count passes max_pieces (default 5000, CLI --max-pieces,
  0 = none) stops before the cut planning with a message (on a huge grid the planning alone
  took over 2 min); Check reports it as too_many_pieces. Web: one finish() for every end of a
  run (result, error, worker crash, page error, Stop button). GUI: a worker thread that dies
  unlocks the buttons. Tested.
- A user file already scaled to print size (174 x 280 x 242 mm, 13 floors 20 mm apart, named
  ..._1-200) was read as metres and scaled again. First fix (dbb0094): units "print", kept as is.
  It still found no floors: every real-world rule (2.4-6 m storeys, 5 cm slab grouping, 1.2 m
  underside, 1.5 m stairs) saw a 0.28 m building.
- Replaced by --from-scale N / "File already at 1:": the mesh is scaled back to real size on
  load (one place), so every step works in real metres; output keeps 1:N unless a scale is set.
  Auto: no unit gives a 2.4-6 m storey but storeys are 2-120 mm (or no floors and over 100 m
  tall as metres) -> scale model; N from the file name, else 3.5 m storeys rounded to a
  standard scale (20 mm -> 1:200). Tested: the 1:100 test house resized to 1:50 gives the same
  pieces, floor cuts and kept elements as the real export at 1:50.
- Slab levels are now measured against the plan footprint (union of triangles projected on XY,
  256-cell raster), not the bounding box: the user file is two towers, each slab 14-19% of the
  box. Result: all 13 floors, 12 cuts under the slabs, 26 pieces on 26 plates. Tested, CLI and
  web (web guessed 1:200 from storeys alone). Open: floor mode reports 14 cut pieces not closed
  on that file.

## Web UI cleanup and input preview (2026-12-03)
- preview.png (core render::preview, every run): cleaned model at print size, iso view from
  the front-left, light-blue usable bed footprint beside it, scale bar of 4 alternating
  segments along X with a round real length (1/2/5 x 10^k m, about 65% of the model width)
  and its printed mm. Header: scale, printed size, real size, source scale of a scale model.
- Web: the Check button is gone (the dry run already runs on load and on every change,
  including units and file scale, which redo the analysis); one Run button. Hints are (?)
  icons with a tip on hover, focus or tap, clamped inside the window (clientWidth, since
  innerWidth grows while a tip overflows). Files can be dropped anywhere (page overlay).
  Tested in the browser pane, desktop and 375 px: 16 tips all inside, no page scroll.
- Later: group the options into clearer sections (user request, deferred).

## Open edges where cut planes meet (2026-12-03)
- User scale model (one connected body of touching elements), floor mode: 14 of 26 pieces not
  closed; OrcaSlicer 2.5.3 --info: e.g. 136 and 58 open edges. Input itself manifold. Tested.
- Causes, all on the line where a floor cut meets the earlier y cut's cap:
  1. earcut drops outline points collinear with their neighbours, so a cap triangle spans an
     edge that the faces beside it split there (coincident slab underside / beam top, each
     triangulated differently): T-junctions. Fix: heal_t_junctions after capping splits an
     unmatched on-plane edge at the unmatched on-plane vertices lying on it.
  2. Two points at the same spot on the plane (an original vertex and a crossing point):
     zero-length edges never pair. Fix: weld_on_plane (1e-7 mm) on faces and cap segments.
  3. Cap triangles were faced by the sign of their own area; for a sub-micron sliver that is
     noise, so one came out reversed. Fix: earcut winds a polygon's triangles alike; the
     facing is read from its largest triangle.
- Result: 0 of 26 pieces open, all 26 parts manifold in Orca. Tested.

## Plan rotation (2026-12-03)
- core/src/orient.rs: kakudai-orient copied from kakudai commit cd0e01f (same author,
  AGPL-3.0-or-later); switch to a pinned git dependency when kakudai is published.
- Auto (default): dominant_z_rotation on the kept model; candidate when >= 50% of the wall area
  agrees (or the footprint rectangle is >= 5% smaller for wall-less shapes). Used when
  layout_estimate (real plan_cuts + pack_plates on per-cell triangle-bound footprints, floor
  cuts included) gives no more plates, then pieces, than the unturned model; a tie goes to the
  aligned frame. report.json plan_rotation: deg, detected_deg, method, confidence, estimates.
- Tested: test house turned 7, 17, 33, -25, 60 deg -> turned back exactly, same size and
  pieces as unturned (unit test); web: 23 deg house -> 202.5 x 122.5 mm, 0 = off.
- Reference model (walls at 3.74 deg, 100% agree), plates auto vs before: 1:50 16/16,
  1:75 8/8 (estimate 10 vs 8 turned, so not turned), 1:75 floors 24/24, 1:50 floors 53/53,
  1:150 floors 13/13, 1:75 floors + interior 21/22 (better), 1:100 floors 14/13 (estimate
  tie, real run one plate worse). 0 open pieces in all.
- User scale model: walls at 0.16 deg, 47% agree: not turned, 26 pieces / 26 plates as before.
- thin_elements now uses each element's minimum-area footprint rectangle (was the XY bounding
  box, so thin parts of a building off the axes were kept): reference 1:75 floors + interior
  drops 4426 elements (was 4376), with or without plan rotation.

## Plate optimisation (2026-12-03)
Research (Online): build-orientation papers weigh support area or volume, build height,
stability and surface quality (Matos et al.; Cambridge 2023 multi-criteria paper; Cardiff 2025
reports 25% less print time from orientation alone). A face needs support when its tilt from
vertical passes a limit; 45 deg is the common default (Prusa: newer printers up to 75 deg).
Bridges of about 20 mm print without support (Melbourne fab lab guide). Packing for fit alone
does not minimise time; grouping similar heights keeps plates even (slicer docs, forums).
Sources: orca.cardiff.ac.uk/id/eprint/183393, cambridge.org (S2732527X23000305a),
help.prusa3d.com/article/modeling-with-3d-printing-in-mind_164135,
ms-kb.msd.unimelb.edu.au/next-lab/3d-printing/design-guidelines,
admiusa.github.io/2026symposium (paper 38), help.prusa3d.com/article/sequential-printing_124589.

Design (core/src/plates.rs), option --optimise-plates (off by default):
- Six poses (a side of the piece's box down). Support = projected area of downward faces over
  the overhang limit, not on the bed, and not covered by an upward face at the same height
  (touching elements: slab on wall, tabletop on legs; Inferred heuristic). Stable = contact
  with the bed >= 2% of the footprint (and >= 20 mm2), height <= 4 x the smaller base side.
  Upright kept unless another pose needs >= 20% and >= 25 mm2 less support.
- Max-rects packer (best short side fit, 90 deg turns, 5 mm gap), tallest first, first plate
  with room. --keep-upright: all upright, the same packer.
- Results (Tested), plates plain -> optimised, support cm2 upright -> printed:
  reference 1:75: 8 -> 10, 7298 -> 2237 (all upright with the new packer: 6 plates);
  1:50: 16 -> 16, 16471 -> 5417; 1:75 floors: 24 -> 20, none turned (storeys stand on their
  slab); 1:50 floors: 53 -> 47, 1991 -> 1824; user scale model floors 26 -> 26; test house
  1:25 floors 32 -> 32, 123 -> 88. Posed plates manifold in OrcaSlicer, inside the usable bed.
  Support figures are the geometric estimate; not checked against a slicer's support volume.

## Plate labels (2026-12-03)
- core/src/plates.rs label_tris: the 8x8 bitmap font (same as the images), 0.8 mm pixels (two
  lines of a 0.4 mm nozzle), 0.2 mm high (one first layer); built pixel by pixel on a shared
  grid, closed, outward. 6.4 mm tall, 6.4 mm per character.
- Each piece's packed footprint gets an 8 mm strip in front; the label sits there as its own
  3MF object ("P01 label"); a turned item turns its label too. Plate STLs carry no labels
  (same piece positions). With labels on, cuts and poses use a bed 8 mm shallower so every
  piece has a strip.
- Also fixed: plates placed turned pieces by their rounded size, so one could sit up to
  0.05 mm past the bed edge; placement now uses exact bounds.
- Tested: every piece labelled, all objects inside the usable bed, no overlaps (3MF parsed):
  test house 1:25 floors 48/48 (32 pieces without labels: they filled the bed), user scale
  model 26/26 (26 plates), reference 1:75 optimised 12/12 (11 plates vs 10), 1:75 floors
  optimised 40/40 (24 plates vs 20). OrcaSlicer: label objects 0.2 mm, manifold.

## Cuts through a model exported as one solid (2026-12-03)
- User report on the 1:200 scale model, floor mode: levels "also divided". The file is one
  connected solid (elements 1), so the planner, which avoids cutting elements, saw one element
  everywhere and cut at the even split, y = 140 mm, just inside one tower (a sliver of it went
  with the other piece). A level is 174 x 280 mm, larger than the P1S usable bed, so one split
  per level is needed. (Their earlier run predated scale-model detection, so no floors at all.)
- Fix: cut_intervals adds, for an element longer than the bed along the axis, one interval per
  triangle carrying a share of its weight, so the cut seeks the smallest section. Tested: the
  cut moves to y = 170 (crossing count 828 -> 462 triangles), through the beams bridging the
  two towers; 13 levels x 2 towers = 26 pieces, now on 20 plates (was 26). Reference model:
  same pieces and plates in 6 runs, 0 open pieces.

## Whole levels in floor mode (2026-12-03)
- Client request (P1S): one piece per level; split a level only when it does not fit.
- Floor mode now tests each storey layer's footprint (vertices of triangles in the layer,
  convex hull) against the usable bed: as it is, else turned in 0.25 deg steps (most room).
  A layer that fits gets no X/Y cuts (per-layer X/Y edges, cells numbered layer by layer);
  on the plate it is turned by that angle before posing and packing. parts/ stay in assembly
  position. report.json whole_levels, parts[].plate_turn_deg.
- Tested, 1:200 two-tower scale model, P1S: margin 5 mm: 7 of 13 levels whole, 19 pieces on 16
  plates (was 26 on 20); margin 2.5 mm: 13 of 13 whole, 13 pieces on 13 plates; with plate
  labels the 8 mm strip takes the room back (7 whole). Plates manifold in Orca, inside the bed.
  Reference model floors: unchanged except 1:150 (one level whole, 13 pieces instead of 14).
- Labels inside the piece's box (done, same day): label_spot rasterises the piece's shadow
  from above (1 mm), finds a free label rectangle with a 1 mm ring (either way round), nearest
  the front; the strip in front stays as fallback. Whole levels are tested against the full
  bed again. Tested: scale model 2.5 mm margin + labels: 13 of 13 levels whole, 13 labels all
  inside; reference 1:75 optimised: 10 of 12 inside, 10 plates (11 with strips only);
  1:75 floors: 26 of 40 inside; test house 1:25 floors (solid pieces): all 48 in strips.
  Labels never touch a piece's shadow (3MF checked at 0.5 mm).

## Support estimate vs OrcaSlicer (2026-12-03)
- Reference 1:75, --optimise-plates with and without --keep-upright; all-plates 3MF with
  enable_support=1, support_type normal(auto), threshold 45; OrcaSlicer 2.5.3 CLI
  --slice 0 --export-statistics. Tested:
  all upright: 7 plates, 173 h (supports 92 h), support 4768 g, model 3114 g;
  laid down where better: 10 plates, 138 h (-20%, supports 57 h), support 3047 g (-36%).
- Estimate (support area) vs Orca support volume per plate: r = 0.86 over 17 plates. Upright
  areas run about 2x high relative to Orca: short spans between walls are bridged without
  support, which the estimate does not model yet (a possible refinement: skip downward faces
  whose span to the nearest wall is under ~20 mm). The bias favours laying down, which the
  slice confirms here.

## Plan rotation tie and CI actions (2026-12-03)
- layout_estimate also sums the piece box areas; plan rotation now turns when it needs fewer
  plates, then fewer pieces, or as many with box area at least 1% smaller. Reference model:
  turned boxes are always larger there, so it stays as exported; 1:100 floors back to 13
  plates (14 with the old tie rule); all other runs equal their best earlier result.
- CI actions moved to the Node 24 majors (checkout v7, upload-artifact v7, configure-pages
  v6, upload-pages-artifact v5, deploy-pages v5, action-gh-release v3); none of their
  breaking changes apply here (GitHub-hosted runners, no dotfiles in the Pages artifact).

## Outline packing (2026-12-03)
- Question: reuse OrcaSlicer code? Its Arrange packs outlines (AGPL-3.0, C++). Considered
  jagua-rs (MPL-2.0, Rust, exact polygons, WASM) and sparrow (MIT, strip packing only).
  Chosen: own raster nesting, no new dependency and no polygon unions of thousands of
  triangles: core/src/nest.rs (now core/src/pack/outline.rs). 1 mm shadow bitmaps (label included), quarter turns,
  tallest first, first plate with room, lowest then leftmost; plate bitmaps grown by the
  5 mm gap. Used only when it needs fewer plates than the box packers.
- Tested (shadows checked at 0.5 mm with 2 mm growth each, so >= 4 mm apart; all on the
  bed and inside it): 1:200 scale model floors 16 -> 13 plates; reference 1:75 optimised
  + labels 10 -> 9; 1:75 floors 24 -> 22; test house 1:25 floors + labels 39 -> 37 (web);
  others equal. Adds under 1 s on the reference model.
- Bugs found on the way: a piece 0.00003 mm over a whole mm got one cell too many and
  "fitted nowhere", and the next piece landed on it; nested pieces were not moved to z = 0.
  Both fixed, with tests.
- Not done: Orca's BridgeDetector idea (bridged spans need no support) for the support
  estimate; Orca 3MF per-object settings (no supports or brim on label objects).

## 2.5 mm default margin, brim warning, centred plates (2026-12-03)
- User request: the margin that keeps every level of the 1:200 scale model whole (2.5 mm) is
  the default, still adjustable, with a warning. CLI, web, desktop GUI and Python all default
  to 2.5 (`pipeline::DEFAULT_MARGIN`).
- Each plate's pieces are centred in the usable bed (half the slack each side), so pieces only
  sit near the edge when they need the room. Then the report warns: report.json `edge_warning`
  {plates, min_edge_mm, message} for plates with pieces (labels included) closer than 5 mm
  (`EDGE_SAFE`) to the usable bed edge; log line and web summary show it. Advice: slicer brim
  at most that wide, or none, or margin 5.
- Tested: 1:200 model, P1S floors + labels: 13 of 13 levels whole, 13 pieces on 13 plates,
  warning on 6 plates (3.2 mm); 1:250 tower scale model floors: 15 pieces on 5 plates, warning on 3
  (2.6 mm); test house 1:50 P1S: centred, 5.5 mm, no warning. 3MF placement checked inside
  the usable bed, no outline overlaps; Orca reads all objects manifold.
- Our 3MF sets no brim; Bambu presets use auto brim (up to 5 mm). Writing the brim width per
  object into the project 3MF (with the per-object label settings) would make this automatic.
- A 1:250 tower scale model was read as feet (16 mm storeys = 16 ft); a 1:N in the name that gives 2-7 m
  storeys now wins (353af14). Under-slab floor cuts left 0.4-0.6 mm slivers (beam drops)
  floating at the top of 11 of its 15 pieces: see Floating slivers.

## Floating slivers (2026-12-03)
- User choice: warn, and a setting: attach to the piece above (default), else drop when the
  piece above would no longer fit; drop; keep. CLI --slivers, web Split tab, desktop GUI,
  report.json `slivers` {found, mode, attached, dropped, kept, max_height_mm, max_length_mm}.
- core/src/sliver.rs: per piece with a z cut above, connected bodies (shared vertex
  positions) that touch the cut, stay clear of the piece floor, are at most 1 m real (and
  half the storey) tall, and touch no other body: triangle-box overlap against the body's
  box grown 0.02 mm, top side lowered 0.02 mm so the cut plane does not count. Revit
  elements set into each other (beams into walls) share no vertices, so the first version
  (upward face under the body) flagged 48 false slivers in the reference model floors; the
  contact test gives 0 there.
- Attach: to the cell of the layer above under the sliver's centre; fits when the combined
  height fits the bed and the plan box (turned by the level's whole-level angle) fits.
- Tested: 1:250 tower model floors: 38 found and attached, no loose bodies left, Orca all
  manifold; 1:200 model and test house: none; reference 1:75 floors and 1:150 floors: none;
  reference 1:75 (bed cuts): 2 (a 29 x 37 x 4 mm body at a z cut with nothing within 1 mm,
  and a 0.4 mm speck). Web: default attach, summary warning, drop reaches the pipeline.
- Python reference pipeline: not implemented.

## Codebase cleanup (2026-12-03)
- Why: run_prepared was one 900-line function, and each new option touched about 8 places
  across CLI, WASM, desktop app and web page. Goal: add features without threading state
  through one body.
- Steps, one commit each, each checked against 13 golden runs (test house, both client
  scale models, reference model; 472 output files and all log lines byte-identical, report
  keys equal apart from the new warnings list):
  1. core/src/pipeline/ split into stages (prepare, clean, layout, cutting, plating,
     output) passing Bed, Model, Grid, Layout (0203320).
  2. Packers in core/src/pack/ (shelf, by_height, outline), one Place, GAP (eb01b8a).
  3. report.json `warnings` [{code, message}] via warn(); web and desktop list it (d1df0c8).
  4. core/src/options.rs: Opts, defaults, OPTIONS table; CLI flags and help, WASM, desktop
     app and web hints (web/options.js, generated, test-checked) from it (be1392f).
  5. Removed r2p-clean, the clean() spike API, R2P_CORPUS hook and debug examples
     (11b4af5; local copies in _archive/removed_2026-12-03).
  6. Python frozen as the reference of the first version (margin default back to 5 mm,
     since it has no centring or brim warning).
- Golden check script (local): scratchpad golden/run.sh; worth keeping as a habit for
  refactors: run before and after, diff sha256 and logs.
- Left as is: the desktop app's own fields and settings save/load (GUI work is deferred);
  output.rs placement of labels (place closure) still mixes rotation cases, a candidate for
  baking rotation into the printed geometry when the 3MF per-object settings change it.

## Per-object slicer settings in the project 3MF (2026-12-03)
- Metadata/model_settings.config, object metadata (Orca/Bambu config keys):
  - pieces within 10 mm of the usable bed edge: brim_type outer_only, brim_width = distance
    minus 0.5 mm (at most 5), or no_brim when that is under 1 mm; others keep the preset's
    auto brim. Why 10: Orca 2.5.3 auto brim was about 10 mm wide on the 188 mm tall test
    house piece (Tested), so 5 mm was not a safe reach.
  - labels: brim_type no_brim, enable_support 0.
  - pieces carrying floating slivers (attached under them, or kept): enable_support 1.
    Without it Orca refuses the piece ("empty first layer ... enable supports"; d8 P09).
  - those pieces get no plate label: with supports on, Orca reported G-code conflicts
    between the label and the piece even with the label 7.8 mm away (Tested; labels on
    other pieces are fine). Labels warning says how many and why.
- Orca CLI facts found on the way (Tested, OrcaSlicer 2.5.3 flatpak):
  - P1S preset extruder_offset 0x2: G-code Y = plate Y - 2. Not a placement error.
  - `--arrange` defaults to auto; pass `--arrange 0` when checking placements. Real pieces
    were not moved either way; a lone 20 mm cube was (y +14 mm).
  - result.json error_string has the reason when a slice fails; the CLI log does not
    name conflicting objects.
- Tested: every plate sliced in Orca with --arrange 0: d8 1:250 floors (5/5), 1:200 floors
  (13/13), test house 1:50 with labels (3/3), reference 1:75 floors (20/20). Brims on all
  40 plates that have one stay on the bed (closest 0.78 mm from the edge, none in the
  cutter corner). Before: d8 did not slice (empty first layer / G-code conflicts).

## Floor cut under the beams (2026-12-03)
- Client frame model (1:200, beams under every slab, columns): with the cut at slab
  undersides each storey kept the beam ring of the floor above across its top, a
  horizontal "ceiling line" printed over air. User: only vertical bars at the top.
- Slab detection also finds `beams`: the lowest downward level (at least 5% of the plan
  footprint) below the underside, within 1.2 m real of the slab top. `--floor-cut beams`
  (web/desktop: "under the beams (frames)") cuts 0.05 mm below it (a cut on the beams'
  own faces left open outlines); slabs without beams fall back to their underside.
- 1:200 model: levels at 22.0 top / 20.5 underside / 18.8 beam bottom (mm); cuts move from
  20.5 to 18.7. Downward faces in the top 2 mm of each piece: about 4,000 to 5,000 mm2 per
  storey with the cut under the slab, 0 with the cut under the beams (79 on one piece; the
  roof piece keeps its own slab). Trade-off: the slab between the beams now starts 1.7 mm
  above the bed, about 2,600 mm2 per piece to bridge or support low.
- Not the default (Tested): on the reference model (masonry) lintels and window heads read
  as beams: top overhangs 2,027 to 11,668 mm2, all lifted overhangs 143k to 798k mm2. d8:
  tops better (20.6k to 12.7k), total worse (82.8k to 96.1k).
- Auto (default since the same day, user request): per slab, cost of each cut from the
  downward faces find_slabs already groups by plane: under the slab leaves the faces from
  the beam bottoms up to just under the slab at the top of the storey below; under the
  beams leaves those from just above the beam bottoms up to the underside lifted above the
  bed. Beams when that cost is under 0.75 of the other. Tested: 1:200 frame model 12 of 12
  floors under the beams; d8, reference 1:75 and 1:150, test house: none (unchanged output,
  matching the overhang measurements above). Orca slices all 13 plates of the 1:200 run.
- Default changed to `beams` at the user's request (same day); auto stays. Known cost: the
  reference model 1:75 floors needs 21 plates instead of 20 and has more overhangs.
- Plate order (user request): plates numbered by their lowest piece, pieces listed in order.
  Outline packing runs three orders on the same shadows (tallest first; piece order, first
  plate with room; piece order, newest plate only) and the layout with the fewest plates
  wins, then the fewest gaps in piece numbers per plate (pack::number_gaps); box packing
  stays a candidate. Plate optimisation keeps tallest first. Tested: no run changed its
  plate count; gaps d8 36 to 0, house 1:25 floors 52 to 0, 1:200 at 5 mm margin 9 to 0,
  reference 1:75 floors unchanged (in order would need more plates). Orca slices d8 (5),
  reference 1:75 floors (21) and 1:200 margin 5 (13).
- Cut audit: a piece counts as not closed only when its open edges enclose 0.01 mm2 or
  more. The 1:200 beams cuts left 4 pieces with hair-thin gaps (a ramp meeting the cut
  almost tangentially; 0.0007 mm wide slivers) that Orca reads as manifold.

## Web 3D view (2026-12-03)
- User request: plate preview, interactive exploded view (like kakudai), keep the view when
  settings change and on reload.
- web/viewer.js (module; three.js r160 vendored from kakudai, MIT, core + OrbitControls):
  results tab "3D", Exploded (parts in assembled position, offsets like exploded.png, explode
  slider, piece colours and labels projected each frame, up to 200) or Plates (plate STL on
  the usable bed outline; report.json bed_origin_mm added for it; previous / next, the plate's
  piece names). The worker passes parts/*.stl and plates/*.stl with each full run.
- Kept in localStorage "revit2print-view": mode, plate, explode amount, camera per mode. The
  camera is kept while the model (file name and scale) stays the same, else framed; Fit
  reframes. No WebGL: the tab says so (the images stay).
- Tested in headless Chrome with SwiftShader (the app's browser pane, hidden, has no WebGL):
  test house exploded and plates, zoom kept through a margin change and re-run, mode / plate
  / camera kept after closing and reopening the page; d8 (1.3 M triangles): 15 labels,
  tab switch 313 ms. Driver: scratchpad cdp/drive.mjs (Node 22 WebSocket + Chrome DevTools).

## Bridge detection: tried, not kept (2026-12-03)
- Idea: flat overhangs whose span between walls is under ~20 mm are bridged by the slicer,
  so they need no support (raster of the faces and of the cross-section just under them,
  runs along X / Y anchored at both ends). Implemented and tested on synthetic portals.
- Reference 1:75 optimised: upright estimate 7,295 to 6,615 cm2 (-9%); one pose changed.
  Most overhang is room ceilings wider than 20 mm.
- Not kept: the P1S process preset our 3MF names ("0.20mm Standard @BBL X1C", OrcaSlicer
  2.5.3) has max_bridge_length = 0 and bridge_no_support = 0, i.e. with supports on every
  bridge is supported, whatever its length (Tested: G-code config). Counting flat spans as
  needing support matches it. Revisit if a preset bridges without support.
- Also in that preset: support_type tree(auto), support_threshold_angle 30 (from the
  horizontal). Our overhang limit is 45 from vertical (= 45 from horizontal), stricter than
  the preset's 60-from-vertical equivalent. Not changed without a slicing comparison.

## Plan rotation: more candidate angles (2026-12-03)
- Candidates: main walls (when they agree, as before), the footprint's minimum-area
  rectangle, and 45 deg to the walls; each scored with layout_estimate. The walls angle may
  still win on 1% less box area; the others only for a clear gain (at least 2 plates, or 10%
  of many, fewer; or as many plates and fewer pieces), since the estimate packs boxes and was
  a plate off the real outline packing on the 1:200 model.
- layout_estimate in floor mode now counts a level that fits the bed whole (fit_angle) as
  one piece, as the real run does; before, 45 deg looked better on the 1:200 model.
- Tested: no reference run turns (reports only gain the candidate list). Synthetic stepped
  building (16 blocks along a diagonal, walls along X / Y): turned 45 deg, 2 plates instead
  of 3 in a full run; a 12-block one: 3 plates either way, fewer pieces turned.
- Bug found by the test and fixed before commit: the first rule ranked pieces before plates.

## Floor cuts a hair past the slab faces (2026-12-03)
- User report: d8 pieces P09, P11, P12, P13 had junk on top, like a badly cut floor of the
  next storey. Cause: slab undersides are not exactly flat (176.196 to 176.2 mm); the cut at
  the main underside height (176.2) left a film of the next slab, a few microns thick, on
  the storey below, spanning its rooms, with its own cap on top.
- Fix: find_slabs keeps per level the main, lowest and highest plane (within 5 cm real of
  the main one; groups chain planes 5 cm apart and can reach much further); undersides and
  beam bottoms use the lowest, tops the highest; floor_cuts cuts CUT_CLEAR (0.05 mm) past
  them. Tested d8: film under piece tops 0 mm2 (was up to ~70 mm2 of film per piece), cut
  faces inside the pieces; 165 floating slivers instead of 57 (bodies hanging from the slab
  that only the film held to the storey below; attached to the piece above, supports on);
  Orca slices all 5 plates. Reference runs: same pieces and plates.

## Slivers dropped by default; flatten under slabs (2026-12-04)
- User report (d8): floors of P08, P12 not flat (a stub and 0.5 mm lintels hanging under
  them), and thin bars across the tops of P08, P12, P13. Cause 1: attached slivers hang under
  the floor of the piece above and lift all of it off the bed (Tested: P12 floor 0.46 mm up,
  P08 2.2 mm). Default slivers is now drop (attach, keep still selectable); the web and
  desktop GUI drop a saved "attach" from before this change once (settings flag v2).
- Cause 2: d8 is a remeshed (subdivided, "liso") model: 30% of its triangles are bevels,
  slab undersides wobble, and edge beams and lintels 0.1 to 0.2 m deep (real) hang under the
  slabs, too small (under 5% of the footprint) to count as beams, so they stay on top of the
  storey below. New option flatten (CLI --flatten M, real metres, default 0 = off): every
  vertex up to M under a slab underside moves up onto it (z only, never reversing the order
  of heights, so walls stay vertical and the mesh closed); zero-area triangles are dropped
  and slabs found again. Tested d8 --flatten 0.2: 99255 vertices moved, slivers 165 -> 3,
  no bars on piece tops, every floor flat except P02, P03 (real beams 0.25 m deep), Orca
  slices all 5 plates. Caveat: a separate body wholly inside the band becomes a flat sheet.

## Pieces copied whole into the level above (fixed 2026-12-04)
- User report: reference model 1:100, P1S, margin 2, every floor, floor cut auto: P13 (the
  top level, printed whole) overlapped P11 and P12. Cause (from 7adbada, cuts CUT_CLEAR under
  the faces): columns ending exactly at the roof underside reach 0.05 mm past the cut; the
  cell range counted them in the level above (`<=`) while the clip test (`edge < mx - tol`)
  did not clip there, so they went whole into both cells. Fix: cell_range uses the clip's own
  comparisons. Tested: no overlapping part boxes; golden h25f (test house 1:25) had the same
  duplication ("volume kept within 100%"), now 0%. Golden case r100auto added.
- Pipeline staged (core): run_staged returns the report up to the plates and a `Files`
  value that writes the 3MF files, images and report.json; Sink::cancelled() is checked
  between stages and files (Err(CANCELLED)). run_prepared = both in a row.

## Web: background files, stop at once, settings files, model 3D view (2026-12-04)
- The worker posts `stage` (report, part and plate meshes) once the plates are packed, then
  writes the 3MF files, images and ZIP (`file` per file, then `done`). The Files step shows
  the count, size and last file (each file with its time in the tooltip); the output row
  lists every file. Tested d8: report and 3D view at 4.5 to 5 s, files 8 to 10 s more.
- A SharedArrayBuffer flag (cross-origin isolated pages) stops a run between stages, files
  or STL chunks; the model stays loaded. A setting change or a new run stops the one in
  progress and starts after it (Tested: stopped 0.5 s after a change in the files phase).
  Without isolation the old behaviour stays (wait, or Stop terminates the worker).
- Export / Import settings: JSON with the form, the run options and the model file name.
- 3D tab, Model mode: the cleaned model at print size from every live preview (Sink::model,
  indexed f32 positions and u32 indices, sent only when an option that shapes it changed),
  flat shaded. Section: off, X, Y or Z, a position slider and flip, on the model and the
  exploded pieces (labels of cut-away pieces hidden); kept with the view in localStorage.

## Longer pieces when they print turned (2026-12-04)
- User report (reference 1:100, P1S, margin 2, every floor, auto): pieces either side of the
  X cut each had part of the U staircase; a 1 to 2 mm strip of the right flight sat on the
  other piece. The stair (one element per storey) spans x 190 to 249; with X pieces up to
  the bed's 234 mm every allowed cut (205 to 234) went through it.
- Fix: axis_limits: along X (or Y) a piece may be as long as the longer bed side when the
  model's other side fits the shorter one (the packer turns it 90 deg). Here up to 252 mm:
  the cut moves to 190 mm, along the stair walls, crossing cost 9.9 instead of 27; the stair
  stays whole on the right pieces. Orca: all 13 plates slice; "floating" warnings on 7
  plates instead of 12. Golden: only r100auto changes.
- Tried and not kept: a section-area term and a penalty for faces parallel to the cut
  (strips): the well between the flights crosses rails, landing and slab joints, and the
  penalty also punished the clean cut at 190 (a slab overlapping the wall by 1 to 2 mm).

## Web page on Preact (2026-12-04)
- User request: a framework for the frontend (chose Vite + TypeScript + Preact with signals),
  then: a 3D view of the original STL, progress bars with counts, 3D tab by default, a clear
  busy state (settings locked, big bar, previous model still usable), no cleaning on option
  changes.
- rust/web is a Vite project: src/ (engine.ts worker client and state, worker.ts, viewer.ts
  three.js class, settings.ts, components/), public/ (coi-serviceworker.js; pkg-st, pkg-mt and
  printers.json from build_wasm.sh). Pages builds web/dist. serve_coi.py serves web/dist;
  `npm run dev` with R2P_REF serves /ref.stl too. The settings keep the old keys
  (revit2print-settings-v1, export files), so saved settings still load.
- Flow: pick a file -> read, weld, prepare (WASM Session.prepare: units, elements, stairs) and
  the Original view (Session.raw_positions: core mesh::display_mesh, vertex clustering to at
  most 2M triangles; Tested: reference 12.4M triangles, read in 3.5 s). Check = dry run (cleaned
  model, summary, pieces per scale); Clean, scale and split = full run. Option changes run
  nothing: a banner says the results are out of date; the Original view follows the scale.
- Progress: core::progress (step, done, total, generation as atomics at a fixed address);
  hooks in the exterior analysis (per element), clean, plan rotation (per layout estimate),
  cut (per element), plating, 3MF files. The page reads them from the shared WASM memory each
  frame. Tested reference: "Exterior 3,839 / 6,116 elements"; d8 "Plan cuts 2 / 4 layouts".
- Tested headless (d8 and reference): load, check, run with files, cancel mid-run then check
  without reading again, orbit while a check runs, single-thread mode (?st), stale banner.
- 3D display styles (user request): shaded, shaded + edges (EdgesGeometry, 30 deg, made once
  per mesh and only for what is on screen), wireframe, x-ray (18% opacity, no depth write,
  blue edges); shadows: a sun fixed in the scene with a 4096 shadow map fitted to what is
  shown, and a ShadowMaterial ground just under it (off in wireframe and x-ray). Kept with the
  view state. Tested headless on d8: all four styles and shadows, no page errors.
- Then (user requests): shaded + edges is the default style (a style saved before is reset
  once); the Preview tab went into Images, each image with a heading; a Files tab: the worker
  sends every output file (no WASM ZIP) and the page packs stored ZIPs on demand (src/zip.ts,
  same format as core/src/zip.rs, no ZIP64: under 4 GB): everything (in a folder named after
  the run, as before), per kind or one file. Tested: Python zipfile reads a page-made ZIP with
  every CRC right; the full ZIP has 36 entries. The download button had vanished: a leftover
  `#output { display:none }` from the old page CSS.
- Then: About tab (the description left the header; version = git tag, commit (+ local
  changes), build time and core crate version, set in vite.config.ts as __BUILD__; Pages
  checks out with fetch-depth 0 for the tags); a cog tab in the settings with Export, Import
  and Reset, Import and Reset showing a table of each change (setting, now, after) first;
  the empty 3D tab shows an animated SVG (a building splitting into coloured storey pieces)
  with the three steps and a Choose an STL file button. Logo: pending (the user's designer).
- Then: welcome blocks showed black on load (no base fill; SVG draws black until the staggered
  animation starts): base fill and `animation-fill-mode: both`. Appearance setting (cog tab):
  system, light or dark, kept in this browser (not in exported settings), as data-theme on
  <html> (set in index.html before the page script, so no flash); the 3D view follows it.
- Then: names: settings tab Model -> Clean, buttons Check -> Clean and Clean, scale and split ->
  Clean and split (the model is already shown at the chosen scale). Tips cut to one line
  (user: "too much text"): a hand-written summary per option (Help.tsx SHORT) with "More in
  the Guide"; a Guide tab holds the steps, the 3D view, the files, every option's full help
  (from the core) and Revit export notes.
- Test hooks: ?url=/ref.stl loads; window.r2p is the engine. The test driver deletes its
  Chrome profile after each run (full /tmp made Chrome refuse a 67 MB download).

## ESTRUCTURAL: tower floors, own cuts per level, ground slab, plates view (2026-12-04)
- User test model ESTRUCTURAL (ASCII STL from Vectorworks, a frame: basement of columns,
  podium, tower), settings 1:100, P1S, every floor. Pieces P74/P75/P78/P79 held four storeys.
- Cause: the tower floors (560 m2) fell under 15% of the podium's plan footprint (3,900 m2), so
  they were not slabs. find_slabs now also takes a level of 5% or more that covers half the
  plan box of what stands on it (within 2 m real above), and an underside of half its slab's
  area. ESTRUCTURAL: 15 slab levels (was 10), the tower one piece per floor.
- The building's plan cuts left strips of the tower 11 mm wide. Floor mode: a level that does
  not print whole gets its own X/Y cuts when the shared ones leave it a strip under 10% of the
  bed or more pieces than its own plan; otherwise the shared cuts stay (aligned pieces pack
  better: replanning every level gave 72 pieces on 56 plates against 80 on 47). Golden: h25f
  48 pieces / 40 plates -> 44 / 38; reference, d8, 1:200 unchanged.
- Ground slab (option ground_slab auto|on|off, default auto): the basement was columns only
  (8 pieces of 6 to 10 loose bodies). Auto adds, when no large upward face lies within 1 m
  of the lowest point, a convex slab (plan hull of what stands on the bed + 0.3 m) 1.2 mm thick
  at print size under it. ESTRUCTURAL: 3167 m2; the first storey now 8 plates of slab and
  columns (more plates in all: 56).
- Plates view like Bambu Studio: every plate in a grid with its number; a click on a plate
  (or the pager) focuses it (the camera slides over, same angle and zoom), the others at 70%;
  hovering or clicking shows the piece's name and plate (exploded view too). Tested headless.
- Web: the step strip is gone (the busy bar and card show progress), Download ZIP sits in the
  header; tips stay open while the pointer crosses to them (bridges and a short delay) and
  show one sentence per line with the Guide link on its own line.

## ESTRUCTURAL: hollow braces, hidden columns (2026-12-04, branch fix/estructural-braces-columns)
- Setup on the Windows machine: VS 2022 Build Tools (C++), rustup stable + nightly (rust-src,
  wasm32-unknown-unknown), wasm-bindgen-cli 0.2.130, npm ci in rust/web, gh signed in (WRITE
  on Scydact/revit2print, not admin). Python not installed. Dev server: .claude/launch.json
  "web" (Vite on 127.0.0.1:8766). Tested: cargo test, build_wasm.sh, npm run build.
- Hollow pieces after split by floor: Vectorworks writes the first triangle of every quad of
  a body, then other bodies, then the second triangles. The file-order run split made each
  truss brace two open halves, cut without caps. split_elements now joins runs of one
  component that are open alone and close together (faces reordered). Revit runs are open by
  edges, so they never close and stay apart. Tested: 563 -> 545 elements, open elements cut
  without caps 39 -> 4, 18 inside-out bodies now turned, 53 -> 49 plates (1:100, every floor).
  The 4 left are columns exported with two internal diagonal faces (non-manifold): source
  defect, left as is.
- Hidden columns: about 40 solid interior columns (most in the storey between the basement
  slabs, z -3 to 0 m, plan 80 x 48 m) score 0.01 to 0.04 on the exterior check, under the
  0.04 threshold: a wide, low storey sees little sky. Not a keep_interior issue (it defaults
  off everywhere). User wants columns kept with keep interior off. In progress: a column
  detector (narrow vertical prism, storey high, something on top within a slab depth, found
  with Bvh::hit_within) kept like stairs. Workaround meanwhile: threshold 0.005 or keep
  interior.
- Done (main): columns are kept like stairs when hidden: an element at least 80% of a storey
  tall (and 2 m), at most 1.5 m across and twice as tall as wide (door frames are shorter).
  ESTRUCTURAL: 39 kept (520 -> 539 elements); still dropped: 3 blocks 2 x 3.5 m (piers or core
  segments, too wide for the rule) and 2 too thin. Reference model: 204 hidden columns kept
  (768 -> 972 elements at 1:100), same pieces and plates. With the brace fix, open elements
  cut without caps 39 -> 6 (1:100, every floor).

## View cube, regression tests, FAQ (2026-12-04)
- 3D view as OrcaSlicer: view cube (CSS 3D, follows the camera; a face looks from it), iso,
  view menu (3D navigator, zoom button, overhangs as a red overlay above 45 deg, outline,
  wireframe, x-ray, realistic = shadows, perspective or orthographic (an ortho camera follows
  the perspective one), axes, gridlines 10/50 mm, focus mode, labels, centre of mass), fit
  the selection (plate in focus or clicked piece), section bar (slider 0 to 1 from the top,
  Set viewing angle, reset). Tested headless on d8.
- core/tests/real_models.rs: d8, ESTRUCTURAL, reference (local only), test house, with the
  settings that broke them plus general checks; models in tests/models/real (README) or
  R2P_REAL_MODELS (absolute path); missing ones skipped. Local links: _archive/real_models.
- FAQ in the Guide tab.

## Interior geometry kept by default (2026-12-04)
- User: removing interior geometry is extra processing, so it is opt-in. Option key stays
  keep_interior (now true by default); the CLI switch is --remove-interior; web and desktop
  show "Remove interior geometry", off. Saved web settings from before drop keepint once (v3).
  Tests that check cleaning set keep_interior false (pipeline.rs house tests, real_models.rs).
- Repo rule from now on: main only gets complete features; multi-commit work on a branch.

## Scale only and 3MF input (2026-12-04, branch feature/scale-only-3mf-input)
- User request: scaling only (no clean, no split) with the STL exported; open 3MF files, one
  plate for now. Desktop GUI left out on purpose: it is being reworked into Tauri by the other
  user (it still reads STL only).
- Scale only: option scale_only (--scale-only, web "Scale only" button between Clean and Clean
  and split). pipeline/scale_only.rs runs right after units and scale are resolved: the welded
  mesh as loaded (collapsed triangles dropped), min corner at the origin, times 1000/scale ->
  scaled.stl, preview.png, report.json {scale_only, model_size_mm, triangles, fits_bed}, warning
  too_big_for_bed. No exterior analysis, so it is instant. Web: worker posts the files with
  `done`; Summary has its own table; staleness compares only scale, units, bed and margin.
- 3MF input: zip.rs ZipReader (central directory, stored and deflated, ZIP64), read3mf.rs (tag
  scanner, no XML crate): root model from _rels/.rels, objects with meshes or components (p:path
  into other model files, cached), build items with row-vector transforms (mirrors turn the
  winding back), unit attribute to mm. Plates from Metadata/model_settings.config (Bambu/Orca):
  plate 1 = lowest plater_id, its model_instance (object_id, instance_id) pairs, instance =
  index among build items with that object id; parts with a subtype other than normal_part are
  skipped. pipeline::load_3mf / load_path (CLI), Session::load_3mf (web worker reads the file
  whole). Tested: user sample CIARA.3mf (Bambu Studio 2.9, 24 plates): plate 1, 1 object, 10,228
  triangles, 126.8 x 134.6 x 21.2 mm; scale only at 1:2 and a full run both work, in the CLI and
  in the dev server.
- Units: a 3MF is mm. With units auto the guess may still find a scale model from storeys or a
  1:N file name; its size fallbacks ("m", "1:100 assumed") are replaced by mm (prepare.rs).
- Tests: zip read-back, 3MF transforms/units, plate 1 only with a mirrored instance, modifier
  parts skipped, not-a-3MF; pipeline: scale only on the test house (warning, no parts), our own
  plate_01.3mf reads back with the triangles of plate_01.stl.
- Not done yet: other plates of a project (a plate choice), 3MF colours/materials, the desktop
  GUI. The 3D view's tab still says "Cleaned" for a scale-only model.

## Split by floor: fewer cuts, buildings, joints, along the slabs (2026-12-05, merged for v0.2.0)
- User report (ESTRUCTURAL): columns and braces cut a hair under the slab above (P12/P14), one
  set of floor levels for two buildings side by side, then P43 and P51 overlapping.
- Elements that end under the floor cut stay whole in the level below (per element `skip` and
  `lift` in the cut grid, layout::z_skips). Buildings: connected 1 m plan cells of the
  footprint (thin ground elements ignored), each with its own floor levels (Floors.mask/owner).
- No overlap: a kept-whole element must not reach into what goes up with the floor (tri_box
  and a winding containment test on its section, geom.rs; heights settle iteratively, they only
  go down). Regression test: core/tests/floor_joints.rs, a synthetic frame (columns into the
  slab, a brace into the beam); it fails on 875b949 (720 mm3) and passes now (Tested).
- Option floor_shape: plane (default) or slabs (each floor's slab elements go up whole when at
  most 1 m thick and inside their storey; crossing elements are cut where they meet the floor).
  On ESTRUCTURAL, the reference model, d8 and the test house both give the same pieces and
  plates with 0 overlap (Tested); slabs moves 451 vs 235 reference-model cuts to the slab
  underside. Plane stays the default until a stepped-floor model shows a difference.
- CLI --render "P12,P14@az,el": a close-up image of named pieces; examples/floor_stats.rs prints
  per-model cut counts and clash checks (R2P_REAL_MODELS, FLOOR_SHAPE, CLASH=1).
- Desktop app: sends the whole options object to Opts::from_json, so floor_shape works there
  with no desktop change.

## Browser memory on 30M-triangle models (2026-12-05)
- User report: a 1.5 GB STL (30M triangles) crashed the page ("worker crashed: out of memory?")
  in Chrome and, in Edge, while writing the 3MF files (threemf::mesh_xml in the stack). A
  page's WASM memory is 4 GB at most whatever the PC has (wasm32; build_wasm.sh max-memory).
- Stand-in: _archive/big/tiled30m.stl (reference model tiled to 30,045,993 triangles, made by
  _archive/debug_tools/tile_stl.py). Peaks, WASM in Chrome (Tested): Remove interior 4025 MB
  -> 2947; 1:100 split by floor (10.8M triangles kept, 34 plates) 3368 -> 2899.
- BVH: leaves of up to 16 triangles (was 4): a third of the nodes, the boxes freed before the
  triangles are copied; native peak 3.4 -> 2.4 GB, no slower, the same exterior (any-hit is
  exact). 3MF: each model file streamed through zip::Deflater (miniz core API), lines
  formatted in parallel windows: no object's XML is held whole (native: 3MF adds nothing to
  the peak now). WASM: the session hands each output file to the worker as it is made
  (run and write_files take on_file(path, data)), so STLs and 3MFs live outside WASM memory.
- A crash with no message or a WASM trap now says the page ran out of its 4 GB and points to
  the desktop app (native: no such limit).

## Lighter runs for weaker PCs; crashes reported (2026-12-05)
- Simplify to print resolution (option simplify, on; CLI --no-simplify): at the start of a run
  each element's vertices are merged on a grid of a quarter of min_feature at print scale
  (mesh::simplify_elements; 25 mm real at 1:250, 10 mm at 1:100), the mean kept, collapsed
  triangles dropped, coincident opposite triangles cancelled (every edge stays walked both
  ways: closed elements stay closed); elements never fuse; ones smaller than a cell go. Thin
  check uses each element's thickness measured before (Prepared::thickness), so it decides as
  on full detail. A cached model simplified coarser than a run needs: NEEDS_RELOAD, the page
  reads the file again once. Not for Scale only.
- Exterior analysis scores only elements that can be kept (not too thin); thin ones still
  block rays. Same result (Tested: --no-simplify identical to before on all models).
- Browser: clean_full.stl (the parts one after another) is listed and joined when saved, not
  held (Sink::wants_full); desktop app link on the welcome screen, About and the memory
  error; a notice above 5M triangles.
- Comparison, CLI, all models x (default, remove interior, floors) (Tested, _archive/compare):
  pieces and plates unchanged everywhere. the 1.5 GB client model (30M triangles): peak 2.2-2.5 -> 1.1 GB,
  34-43 -> 11-12 s, files 1.46 GB -> 118 MB; reference: 1.1 -> 0.43 GB, 13-22 -> 6-7 s,
  824 -> 184 MB; d8 and smaller: about the same. Elements kept identical except with remove
  interior (scores sampled on simplified surfaces: reference 757 -> 774, client model
  766 -> 759). The client model by floor: one 1.4 mm3 thin curved element cuts with a 0.1 mm3 gap
  (open piece warning, as the base has on another element by default); fallbacks that keep
  folded elements whole cost half the savings, not taken.
- The client model in Chrome (headless, capped): WASM peak 3015 -> 1112 MB (the load), check 16 ->
  2 s, split with files 48 -> 4 s, whole tab 7.6 -> 2.9 GB.
- 3D view: a Simplified tab next to Original (Sink::simplified, once per load when a run
  simplifies): the whole model as the engine works on it, in the original's frame, so the two
  compare by switching tabs (display mesh above 2M triangles, as the original).
- Crashes: a panic or out-of-memory on a rayon pool thread killed only that thread and the
  page waited forever ("Writing the print files" with a stack only in the console). Now the
  WASM panic hook and (threaded nightly build) alloc error hook write the message into
  progress::CRASH in shared memory; the page polls it with the progress and ends the step
  with the message. Desktop: release aborts on panic, so a hook shows a dialog first.
  Hidden option debug_crash (true or "oom"; page: ?debug_crash, ?debug_crash=oom) tests it:
  both reported in about 1.5 s (Tested, Chrome and the desktop self-test).

## Storey floors under 15%; display mesh just over 2M (2026-12-06)
- PROYECTO KYLIE (tower with wide balconies, 2.02M triangles): split by floor found 7 of 15
  slabs. The middle floors are real 30 cm slabs of 50 to 96 m2 every 3 m, under the 15%
  threshold (about 100 m2) and under half of what stands on them. find_slabs now also takes
  levels of 5% or more that repeat at a storey height: three or more in a row, equally
  spaced within 5 cm, 2.4 to 6 m apart. KYLIE: 15 slabs, 16 levels (Tested). split.rs test
  small_floors_every_storey_are_slabs (fails without the rule). Real-model tests (d8,
  ESTRUCTURAL) pass.
- The Original view looked wobbly on KYLIE (window frames bent): display_mesh started its
  vertex-clustering grid at a size meant for models far over the 2M budget, so a model 1%
  over became 349k triangles on an 8 cm grid. Now the finest grid within the budget: a
  triangle survives when its corners land in three cells, counted in parallel without
  clustering, the grid searched (x2, then halved in log to 5%) and the mesh clustered once.
  Tested: KYLIE 2.02M -> 2.00M in 0.46 s (was 349k, 0.07 s); 4.7M -> 1.79M in 0.42 s (was 218k);
  12.4M -> 1.57M in 0.61 s (was 490k, 0.23 s). The Simplified view and Scale only use the same
  function. Test display_mesh_just_over_the_budget_is_barely_touched.

## Piece numbers on the pieces (2026-12-06, v0.4.0)
- Request: A new option: each piece carries its own name (P01, P02...) on an **inside floor or wall** of the piece, when it fits. Hidden once the model is assembled; readable while sorting pieces. Then (user): every piece should carry its number so
  assembly is easier; asked for it adjustable and optional. Designed in a handoff note on
  `feature/piece-labels-inside` (the original design: candidate faces by plane, an "inside"
  ray, never on a cut plane), built and merged the same day.
- `core/src/pipeline/piece_labels.rs`, run after `slivers`, before `write_parts`. Option
  `piece_labels` (CLI `--piece-labels MODE`, page select "Piece numbers on the pieces"):
  `off` (default), `inside` (raised on a covered floor or wall), `inside_under` (else
  engraved into the underside), `under` (always engraved underneath), `inside_outside`
  (else raised on an outside face). The user asked for it adjustable and optional, with the
  goal that every piece carries its number for assembly.
- Raised text 0.4 mm, sunk 0.02 mm; engraving 0.4 mm deep: the face is triangulated again
  with earcut around the text's pixel grid (outline points earcut drops are split back in)
  and checked by area; a face that cannot be redone cleanly is skipped.
- Cut faces and clashes: rays from just behind the face against the other pieces (a piece
  touching the face, or anything within the text and 0.6 mm, rules the cell out). This also
  covers cuts at lifted heights (`Grid::lift`), which the plane rule in the design missed.
- Text 6.4 mm (0.8 mm pixels), else 4.8 mm (0.6 mm). `R2P_DEBUG_LABELS=1` prints each spot.
- Tests: `piece_labels` unit tests (covered room on the floor, open room on a wall, none on
  an open slab or a cut top, engraved pieces closed and lighter, too thin not engraved,
  under and outside modes); `pipeline.rs` `piece_labels_inside_the_storeys` (test house by
  floor: inside labels off the cuts, parts closed; inside_under: every piece, parts closed).
- Not done: OrcaSlicer check of a labelled 3MF by hand; a client model the design note named
  was not on this machine.

## Simplify at min feature 0; flat faces merged (2026-12-07)
- Simplify did nothing at min feature 0 (its grid was a quarter of the min feature): a
  30M-triangle client export ran whole and the browser ran out of memory. The grid now
  falls back to a 0.4 mm nozzle (0.1 mm printed); min feature 0 still keeps thin parts.
  What it drops there at 1:100 (Tested): glass 1 mm thick (0.01 mm printed), 6.4 mm
  panels, bits under about 2 cm every way; frames stay. Test min_feature_0_still_simplifies.
- Page: a reload after a finer min feature (NEEDS_RELOAD) starts a fresh worker (WASM memory
  never shrinks); the overhang shader named its variable `mv` where three.js's clipping
  chunk needs `mvPosition`, so every view broke while it was on (Tested, headless Chrome,
  with the old shader as the control). The app icon is the favicon and sits by the title.
  "Names in it" (exploded view) is always on in the page.
- Merge flat faces (`merge_flat`, on; CLI `--no-merge-flat`; `pipeline/merge_flat.rs`):
  Revit writes walls, frames and slabs as patchworks of triangles meeting at T-junctions.
  Each run of touching triangles in one plane (within 0.5 um printed) is filled again from
  its outline (edges split at the Ts, earcut, points it drops put back by ear-clipping); a
  second pass leaves out outline points that every face around them only passes straight
  through, so a wall and its narrow sides shrink together. A face changes only when: the
  same area in its plane and in 3D (1e-4), the new triangles' outline equals the old edge
  for edge (so the same region), every new triangle within 0.25 deg of the plane (no crease
  lines in the view; Tested on a column part: drawn edge length 181.4 -> 179.7 m), and no
  edge of the piece left open that was not. Deterministic (loops built in sorted order).
  Runs on the finished pieces (after every other step, so cuts, pieces and plates are the
  same: Tested with `_archive/compare/run.sh`, every model and config identical to
  `--no-merge-flat`) and on cleaned.stl. Tested part by part (`merge_run.sh`,
  `merge_parts.py`, min feature 0, default and by floor with piece numbers): closed parts
  and part boxes unchanged, no open edge added, area within 2e-6; triangles 46-47%
  (reference, files 339 -> 156 MB), 72-73% (the 1.5 GB client model, 271 -> 199 MB), 55-78%
  (house, ESTRUCTURAL), 97% (d8). What is left is mostly curved or faceted. Costs 0.5-2 s,
  up to about 150 MB more peak (d8, reference).
- `merge_flat_early` (off; CLI `--merge-flat-early`; page "Merge before cleaning too"):
  also merges each element with Simplify, before cleaning, refusing slivers (a cut across
  one gives two points almost together). Fewer triangles for every later step (reference
  1.13M -> 0.98M kept), but cut planning weighs elements by triangles (1 + n/5000, and per
  triangle for long elements), so cuts can land elsewhere: the client model by floor, X cut
  70 -> 68 mm, where the cutter cuts some elements badly (1 -> 8 cut pieces not closed; one
  such element, 507, already cuts badly at 41 of 399 heights without any merge). For
  testing whether the planner does better on real features.
- Clean writes cleaned.stl (the cleaned model at print size as placed, flat faces merged per
  element) with preview.png and report.json; the page lists them in Files and the ZIP, as
  Scale only does.
- Piece numbers (v0.4.0) were not the same run to run: engraving built its outline loops in
  hash order. Now sorted (Tested: ESTRUCTURAL by floor, parts identical over two runs).
- Debugging: `R2P_DEBUG_MERGE=1` (why faces were left), `R2P_DEBUG_CUTS_DUMP=DIR` (with
  `R2P_DEBUG_CUTS=1`, or `R2P_DEBUG_CUTS_EL=N` for one element: the element as cut, as STL).

## Progress steps; the merge in the browser (2026-12-07)
- Step list: loading is Read, Weld, Units, Elements (triangles counted), Stairs (elements
  counted), 3D view; Clean and Clean and split show only the steps that run: Simplify,
  Merge flat faces (before cleaning), Exterior (only with Remove interior), Clean, Plan
  cuts, then cleaned.stl, or Cut, Merge flat faces, Plates, Files (the bar now follows the
  3MF writing). Each step shows its own time, not the time since the start. Core progress
  ids 7-12 (SIMPLIFY, MERGE_EARLY, MERGE, EXPORT, ELEMENTS, STAIRS); a reused simplify or
  early merge logs a line, so its step ends.
- The early merge took 37 s in the page on the client model (0.5 s native). The 1-thread
  WASM build took 5.5 s, 24 threads 7.6 s: the threads waited on each other. The threaded
  WASM build has one allocator behind one lock, and the merge allocated per edge and per
  face (millions of small maps and lists). Now buffers are reused per thread (`Pooled`,
  thread-local, returned on drop) and the triangulator is `earcut` (keeps its memory per
  thread), with earcutr as the fallback for a face earcut does not fill (earcut alone: house
  by floor 82% of the triangles, earcutr 60%, both 60%). Page: 37 -> 3.8 s; native 0.4 s.
  Same parts on every model (merge_parts.py), d8 and the client model slightly smaller.
- build_wasm.sh writes to target/pkg-stage and copies over web/public/pkg-*: writing there
  directly (wasm-bindgen, sed -i renaming a new file over the old) left the running Vite dev
  server answering the rayon helper with its index.html, and the page failed with "Failed
  to fetch dynamically imported module" until the server restarted.

## Queue (user requests, 2026-12-03)
1. Plate optimisation: done (see "Plate optimisation" above). Possible next steps: score poses
   by support volume (area x height) instead of area; check against a slicer; part strength
   (layer direction across thin walls) is not scored yet.
2. Piece labels on the plate: done (see "Plate labels" above).
3. Plan rotation at any angle: done (see "Plan rotation" above). Possible next step: try a
   few more candidate angles (footprint rectangle, 45 deg) through layout_estimate.
4. Group the web options into clearer sections: done (desktop layout with tabs and live
   steps). Desktop GUI version deferred.

## tools/ caveat (now `_archive/debug_tools` and `python/tools`)
Debug helpers from this session, not polished: some hardcode the reference model's
bounding box (render_views.py) or expect lab.npy/score.npy from older runs
(plan_slice_check.py, find_stairs_debug.py, body_info.py). render_exploded.py and
stair_cutaway.py work on any output folder / STL.

## Artifacts
Session outputs (reference-model results, early check images, legacy scripts) are kept
locally in the git-ignored `_archive/` folder, with an index there. They are not published.

## Chat timeline (short)
1. Asked for ways to drop interior walls from a Revit STL; gave Revit view-filter,
   script, and slicer/Blender options; wrote tools/strip_interior_simple.py.
2. Ran on the reference model on the laptop; iterated (see "How it evolved").
3. Zipped and sent the cleaned STL; user reported stairs missing; fixed.
4. Scale 1:75 given: 585 x 268 x 257 mm, thin-feature analysis, split advice.
5. Asked for open-source splitters: slicer Cut tools (Orca/Prusa/Bambu), Blender,
   SnapSplit add-on, Chopper research; noted overlapping-element caveat.
6. Designed the 3-step procedure; built revit2print.py; ran at 1:75.
7. Packed into Alt3dStudioTools/revit2print with GUI, Windows launcher/exe build,
   skill, notes. Web-app question answered in planning section above.
