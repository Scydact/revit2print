# revit2print in Rust

The full revit2print pipeline (clean, scale, split, plates, images, report) in
Rust. One core crate builds three front ends:

| Front end | What | Binary / entry |
|---|---|---|
| CLI | Every option, for scripts | `revit2print` |
| Web page | Static, client-side, WebAssembly (Preact + Vite page) | `web/` |
| Desktop app | The web page in a native window (Tauri 2), the core running natively | `desktop/`, `revit2print-app` |

The slow part (reading and the exterior analysis) is cached per file in the desktop app and the
web page (`pipeline::Prepared`), so after a Check, Run and any change of scale, bed,
threshold or min feature take well under a second. Changing export units redoes it.
Plan rotation (`--plan-angle auto|off|DEG`, GUI and web "Plan rotation"): auto finds the
main wall direction (`core/src/orient.rs`, copied from kakudai's kakudai-orient crate) and turns
the model about Z to it when an estimate of the layout (same cut planning and plate packing,
on per-cell footprints, floor cuts included) needs no more plates and pieces than the model as
exported. Z is never tilted, so floors stay level. The thin-element check measures each
element across its own footprint rectangle, so panes and railings count as thin at any angle.
Plate optimisation (`--optimise-plates`, GUI and web "Optimise plates"): each piece prints in the
pose that needs the fewest supports (overhangs over `--overhang` degrees, default 45; upright unless
another side down is clearly better and stable), and plates are packed tallest first with a
max-rects packer that turns pieces 90 degrees in plan. `--keep-upright` ("Lay pieces down" off)
keeps every piece upright: usually fewer plates, more supports. `parts/` stays in assembly
position. Code: `core/src/plates.rs`.
Plate labels (`--plate-labels`, "Label pieces on the plate"): each piece's name (P01...) one layer
(0.2 mm) high on the plate, 0.8 mm font pixels, in the 3MF files only. It goes in a free spot
inside the piece's own box seen from above (an L, a courtyard, the corners of a turned level) when
there is one, else in an 8 mm strip in front that the packer keeps free. Plan cuts are planned for
a bed 8 mm shallower so every piece has room; whole levels are tested against the full bed.
Split by floor keeps each level whole when it fits the bed, turned in plan on the plate when it
only fits at an angle; only levels that fit at no angle get plan cuts (report.json
`whole_levels`). A smaller `--margin` lets more levels fit; the default is 2.5 mm. Each plate's
pieces are centred on the bed, and report.json `edge_warning` names plates whose pieces still come
within 5 mm of the edge, where a normal slicer brim may not fit.
Plates are also packed by outline (`core/src/pack/outline.rs`): each piece's shadow from above, label
included, as a 1 mm bitmap, placed lowest-leftmost with quarter turns on plate bitmaps that keep
the 5 mm gap, so pieces use the empty parts of L shapes, courtyards and turned levels. The
result is used when it needs fewer plates than packing by boxes (report.json `packing`).
Every run (CLI, GUI, web) also writes `preview.png`: the cleaned model at print size in an
iso view, the usable bed beside it and a map-style scale bar (real metres and printed mm).
The web page is laid out for a desktop browser (it stacks on narrow screens): settings on the
left in tabs (Print, Clean, Split, Plates, and a cog for settings) with the file drop above and two
buttons, Clean and Clean and split, below; results on the right in tabs (3D, Summary, Images, Files, Log, About)
under a live step strip with counts (Read 312 / 622 MB, Exterior 410 / 6,116 elements, Plan cuts
2 / 4 layouts, Files 5, 38 MB...). Picking a file only reads it and shows it in 3D as exported
(Original; simplified above 2M triangles); Clean adds the cleaned model, Clean and split the
exploded pieces and plates. With no model, the 3D tab shows a short animation of what the app does and a
button to choose a file. The About tab has the version (tag, commit, build time; set by
`vite.config.ts` from git, so Pages checks out the full history). The cog tab of the settings
exports, imports and resets them; import and reset first list each setting that would change.
The Files tab downloads everything as one ZIP, a ZIP per kind (slicer project, plates as 3MF
or STL, parts, images, model and report) or single files; the page packs the ZIPs itself. The
3D view has display styles (shaded + edges by default, shaded, wireframe, x-ray),
shadows from a fixed sun onto a ground, and a section plane across X, Y or Z. Option changes run nothing: the results say when they are out of date.
While a model is read, checked or cut the settings are locked and a big progress bar with Cancel
shows (a card when there is nothing to look at yet; along the bottom otherwise, with the 3D view
still usable). Option help is behind (?) icons, and an STL can be dropped anywhere.

## Layout

| Path | What |
|---|---|
| `core/src/stl.rs` | Streaming STL reader (binary and ASCII) |
| `core/src/mesh.rs` | Weld, Revit element split, units, stairs, thin filter |
| `core/src/bvh.rs`, `visibility.rs` | BVH and exterior visibility (the clean step) |
| `core/src/split.rs` | Cut planning, floor slabs and floor cuts |
| `core/src/pack/` | Plate packing: `shelf` (boxes in rows), `by_height` (max-rects, tallest first), `outline` (1 mm shadows); one `Place` type, `GAP` |
| `core/src/cut.rs` | Axis-aligned plane cut with caps (earcut), watertight check |
| `core/src/render.rs` | assembly.png and exploded.png |
| `core/src/pipeline/` | Orchestration (`mod.rs`: options, `run_prepared` calling the stages in order), one file per stage: `prepare` (cached analysis), `clean`, `layout` (plan rotation, scale, floors, cut grid), `cutting` (pieces, slivers), `plating` (pose, labels, packing), `output` (files, images, report parts) |
| `core/src/threemf.rs` | 3MF export: one per plate (any slicer) and one Orca/Bambu project with all plates |
| `core/src/zip.rs` | ZIP writer (stored or deflated) for 3MF and the browser download |
| `cli/` | `revit2print` CLI |
| `desktop/` | Desktop app (Tauri 2): `src/main.rs` (commands around `pipeline`), `tauri.conf.json`, `icons/` (placeholders) |
| `wasm/` | wasm-bindgen wrapper (`Session`), feature `threads` = wasm-bindgen-rayon |
| `web/` | The page (Preact, TypeScript, Vite; three.js, MIT): `src/` (see Web page), `public/coi-serviceworker.js` (isolation service worker for GitHub Pages, third party, MIT); `public/pkg-st/`, `public/pkg-mt/`, `dist/` are build output |
| `serve_coi.py` | Local server for `web/dist` with COOP/COEP headers |
| `build_wasm.sh` | Builds both WASM variants |

Options: `core/src/options.rs` holds `Opts`, its defaults and `OPTIONS`, one table of each option's JSON key, CLI flag and help text. The CLI parses flags and prints its help from it, the WASM build and the desktop app build `Opts` with `Opts::from_json`, and the web page fills its hints from `web/src/options.ts`, generated from the table (`R2P_UPDATE=1 cargo test` rewrites it; a test fails when it is stale). A new option: a field and default, an `OPTIONS` entry, an arm in `Opts::set`, then its control in the web page (and desktop app).

Warnings: stages call `warn(rep, log, code, message)`; it logs the line and adds {code, message} to report.json `warnings` (always present, last). The web summary and desktop app list them as they are, so a new warning needs no front-end code. Codes so far: too_many_pieces, no_floors, open_cuts, slivers, labels, brim.

## Build and run (Linux)

```
cargo build --release -p r2p-cli
target/release/revit2print MODEL.stl --scale 75 --bed bambu [--dry-run]
cargo test --release -p r2p-core
```

CLI options: `--scale --bed --units --margin --threshold --min-feature --remove-interior
--no-rotate --floors --floor-cut --out --dry-run --no-exploded --no-labels --no-3mf`, plus `--threads N`.
Split by floor (`--floors`) and real printers (`--printer`, `--list-printers`) are Rust only.
Any scale > 0 works (`--scale 1` is full size). A Run that needs more than 5000 pieces stops with a
message before cutting (a Check still reports the count); `--max-pieces N` changes the limit, 0 = none.
An STL that is already a scale model (mm) is scaled back to real size before cleaning and splitting,
so floors, stairs and thin-element checks work as on a Revit export: `--from-scale N` ("File already
at 1:" in the GUI and web app). With units auto it is detected (storeys of 2 to 120 mm, or no floors
and over 100 m tall read as metres); N comes from the file name (`_1-200`, `1:200`), else from the
storey height (3.5 m storeys, rounded to a standard scale). The output keeps that scale unless one
is set (`--scale` is optional for a scale model).

Input can also be a 3MF (CLI and web app; not yet the desktop GUI): the build items placed by their
transforms, components followed (also into other model files of the package), modifier, negative and
support parts left out. A Bambu Studio / OrcaSlicer project with plates gives plate 1 only for now
(`core/src/read3mf.rs`; ZIP reading in `core/src/zip.rs`). A 3MF is read in mm, as its file says;
with units auto it is a scale model only when its storeys or its file name say so.

Scale only (`--scale-only`, web "Scale only"): nothing cleaned or cut; the whole model as loaded at
print size as `scaled.stl` (min corner at the origin, on z = 0), with preview.png and report.json
(`scale_only`, `model_size_mm`, `fits_bed`, a `too_big_for_bed` warning). Code:
`core/src/pipeline/scale_only.rs`. To rescale a printed model: `--from-scale 100 --scale 200`.

The printer list `core/src/printers.json` comes from OrcaSlicer's printer profiles
(v2.5.3); `tools/gen_printers.py` has the steps to regenerate it. `build_wasm.sh` copies it
to `web/public/printers.json` for the page's picker.
Run `revit2print --help` for details.

## Windows

`build_windows.sh` cross-compiles the CLI from Fedora into `dist/windows/`
(needs `mingw64-gcc mingw64-winpthreads-static` and `rustup target add x86_64-pc-windows-gnu`).
The desktop app is built on Windows (WebView2, already part of Windows 10 and 11), as release.yml
does: `cargo tauri build` in `desktop/` gives the NSIS and MSI installers.

## Desktop app

```
sudo dnf install webkit2gtk4.1-devel libsoup3-devel javascriptcoregtk4.1-devel librsvg2-devel   # Fedora, once
cargo install tauri-cli --version "^2" --locked
cd desktop
cargo tauri dev      # starts the web dev server (npm run dev) and the app on it, reloads on edits
cargo tauri build    # the page into web/dist, then target/release/revit2print-app and bundles
```

- The page is the web page: `web/src/native.ts` stands in for the worker when it runs in the app
  (`window.__TAURI__`), speaking the same messages through the commands in `desktop/src/main.rs`.
  So engine.ts and the components are shared; new page features reach the app with no extra work.
- The core runs natively, all threads, no WASM memory limit. The session (loaded model,
  analysis, output files) lives in the app; logs, read progress and written files come as events
  (`r2p-log`, `r2p-read`, `r2p-file`), the step counters are polled (`progress`), Cancel sets a flag
  the pipeline checks.
- Files: STLs open by path (the system's dialog, or a drop on the window), so a large model is not
  copied through the page. Downloads (`<a download>` in the page) open a save dialog.
- Large results (meshes, files the page shows) are staged in the app and pulled in 4 MB chunks
  (`outbox`): one response of hundreds of MB is slow and blocks the page while it arrives.
- `?wasm` in the app's URL runs the WASM worker instead, to compare the two in one window.
- Icons in `desktop/icons/` are placeholders until the logo is ready.

Smoke test without a person at the window (WebKitGTK has no WebDriver here): the app runs a
script in its page when `R2P_SELFTEST` is set (`desktop/src/selftest.rs`). `desktop/selftest.js`
opens an STL (and a 3MF by drop), runs Clean, Clean and split, Scale only, saves single files and
ZIPs into `R2P_SAVE_DIR` instead of asking, and exits 1 on a failure:

```
R2P_SELFTEST=desktop/selftest.js R2P_SAVE_DIR=/tmp/r2p R2P_STL=../tests/models/test_house_3storey_mm.stl \
  cargo run -p r2p-desktop          # with the web dev server running (npm run dev)
```

## Web page

```
rustup target add wasm32-unknown-unknown
rustup toolchain install nightly --profile minimal --component rust-src --target wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130 --locked   # must match Cargo.lock
./build_wasm.sh                          # WASM into web/public/pkg-st, pkg-mt (staged in target/, safe with the dev server running)
cd web && npm ci
npm run dev                              # http://127.0.0.1:8766, reloads on edits
npm run build                            # type-check, then the site in web/dist
python3 ../serve_coi.py                  # serves web/dist (as deployed) on the same port
```

- The page: Preact with signals, TypeScript, Vite (`web/src`): `engine.ts` (worker client and
  run state), `worker.ts`, `viewer.ts` (three.js), `settings.ts` (form, saved in the browser,
  export / import), `components/`. `src/options.ts` is generated (option help).
- Deploy: `.github/workflows/pages.yml` builds the WASM and the page and publishes `web/dist` to
  GitHub Pages on every push to main. Any other static host works too: copy `web/dist`.
- Threads need cross-origin isolation (COOP/COEP headers). The Vite servers and `serve_coi.py` send them.
  GitHub Pages cannot, so `coi-serviceworker.js` (coi-serviceworker 0.1.7, loaded first in the
  page head; it reloads the page once) adds them.
  Without isolation the page falls back to the single-thread build.
- The threaded build needs explicit linker flags on current nightly
  (`--shared-memory`, `--import-memory`, TLS exports); see `build_wasm.sh`.
- Progress: `core::progress` keeps four counters (step, done, total, generation) in a fixed
  place; in the threaded build the page reads them from the shared WASM memory every frame,
  so the bars move while every thread is busy. The single-thread build updates per step.
- Test hooks: `?url=/ref.stl` loads the model given to `serve_coi.py --ref MODEL.stl` (or
  `R2P_REF=MODEL.stl npm run dev`); `?st` forces single thread; `window.r2p` is the engine
  (signals `phase`, `checkResult`, `runResult`; `check()`, `run()`, `cancel()`), and
  `window.r2pViewer` the 3D view.

## Debugging

- `R2P_DEBUG_FLOORS=1`: the split by floor prints, per element, which floor cut it skips or
  where it is cut instead (`pipeline/layout.rs`, `z_skips`).
- `R2P_DEBUG_CUTS=1`: each closed element whose cut pieces come out open, or lose more than
  0.1% of their volume, with its size and volumes (`pipeline/cutting.rs`).
- `R2P_DEBUG_MERGE=1`: why flat faces were left as they were, by reason (count, triangles)
  (`pipeline/merge_flat.rs`).
- `R2P_DEBUG_CUTS_DUMP=DIR`: with `R2P_DEBUG_CUTS=1`, each element it reports, as cut, to
  `DIR/elN.stl`; `R2P_DEBUG_CUTS_EL=N` dumps element N whatever happens.
- `debug_crash` (hidden option; in the page `?debug_crash` or `?debug_crash=oom`): a panic, or
  running out of memory, on a pool thread while the files are written, to test that crashes
  reach the page (and the desktop app's dialog).
- `cargo run --release -p r2p-core --example floor_stats` per-model piece counts and clash
  checks of the split by floor; `--example simplify_stats MODEL.stl [cells]` what the
  print-resolution simplification leaves of a model per cell size.
  `--example thin_list MODEL.stl SCALE` lists the elements the thin check drops at that scale
  (thinnest dimension, size, height).
- `R2P_REAL_MODELS=DIR cargo test` also runs `core/tests/real_models.rs` on the models in DIR
  (see `tests/models/real/README.md`).

## Legacy

The first Python version (trimesh, Tkinter GUI), the egui desktop app and the Python vs Rust
comparison scripts are in the `legacy` branch (as of v0.1.0), not maintained.
