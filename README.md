# revit2print

Turn a Revit STL export into cleaned, scaled, bed-sized parts ready to slice.

1. **Clean.** Keeps only what is visible from outside (plus stairs). Interior walls,
   furniture and features too thin to print at the chosen scale are dropped.
2. **Scale.** Detects the export units and scales to the architectural scale you pick (1:75, 1:100...).
3. **Split.** Uses the fewest pieces that fit your printer. Cut planes go where they cross the fewest
   elements (usually slab tops and gaps between blocks), and cut faces are closed. Pieces are packed onto as few plates as possible.

Output: STL and 3MF plates, a single 3MF project with every plate for OrcaSlicer and
Bambu Studio, separate parts, an assembly map, an exploded view and a JSON report.

![Exploded view of the synthetic test house at 1:25, split into 16 pieces](docs/images/exploded_test_house.png)

## Use it

| Way | How |
|---|---|
| **In the browser** | Open the GitHub Pages site of this repository. It runs fully offline in WebAssembly, and the model never leaves your computer. |
| **Desktop app** | Windows: download `revit2print-gui.exe` from Releases. Linux: build from source (below). |
| **Command line** | `revit2print MODEL.stl --scale 75 --bed bambu` (Releases, or build from source) |

Windows and Linux builds of the CLI and the desktop app come from GitHub Actions: tagged
versions on the Releases page, and a build of every commit under Actions > CI > the run >
Artifacts (kept 30 days).

Workflow: choose the STL and it is analysed right away. Change scale, bed or options and
the piece counts update live. Then press **2. Clean, scale and split** and collect the files.
Hover over or read the hint under any option for help.

![Desktop app](docs/images/gui_rust.png)

## Export from Revit

- Export from a **3D view** as **STL** (binary or ASCII, any units).
- Do not merge or simplify on export: the tool relies on Revit writing each element as
  its own block of triangles.
- Optional: hide furniture, casework and interior walls in the view first. They are
  removed anyway, but the export gets smaller.

## Output folder

| File | Use |
|---|---|
| `plates/plate_NN.stl`, `plates/plate_NN.3mf` | One bed each, pieces already laid out. The 3MF opens in any slicer |
| `all_plates_orca_bambu.3mf` | Every plate in one project for OrcaSlicer / Bambu Studio. Select the same printer before opening |
| `parts/PNN_xXyYzZ.stl` | Single pieces in assembled position (reprints, custom layouts) |
| `assembly.png` | Plan and elevation: which piece goes where and on which plate |
| `exploded.png` | The pieces pulled apart, one colour each |
| `clean_full.stl` | Whole cleaned model at print scale, for a visual check |
| `report.json` | Units, cuts, piece sizes, plate assignment, cut quality check |

Slicing tips: print pieces upright, enable supports for cantilevered slabs and balconies,
and keep the brim margin at least as wide as any skirt or brim your slicer adds.

## Options

| Option | Default | When to change |
|---|---|---|
| `--scale` | (required) | Scale denominator: 75 means 1:75 |
| `--bed` | `bambu` (256 cube) | `a1mini`, `mk4`, `core-one`, `xl`, `ender3`, `k1`, or `WxDxH` in mm |
| `--units` | auto | When the detected units are wrong (`m mm cm ft in`) |
| `--margin` | 5 mm | XY space kept free per side for brim or skirt |
| `--threshold` | 0.04 | Raise if interior walls survive; lower if exterior walls in light wells disappear |
| `--min-feature` | 0.4 mm | Your nozzle width; `0` keeps everything |
| `--keep-interior` | off | Section or cutaway models |
| `--no-rotate` | off | Do not turn the model 90 degrees in plan |
| `--no-exploded`, `--no-labels`, `--no-3mf` | off | Skip outputs |
| `--dry-run` | off | Report only |

## Build from source

```
cd rust
cargo build --release            # target/release/revit2print and revit2print-gui
cargo test --release
```

Web app, Windows cross-compiling and developer notes: [rust/README.md](rust/README.md).
The original Python implementation is in [python/](python/README.md). Design notes and
test results are in [NOTES.md](NOTES.md).

## Known limits

- An STL welded into one shell cannot be split into elements. Clean it in Revit
  instead (view filters) and use `--keep-interior`.
- Stairs are found by evenly spaced treads; ramps are not treated as stairs.
- Thin-feature removal uses each element's bounding box.

## Repository layout

| Path | What |
|---|---|
| `rust/` | Main implementation: core library, CLI, desktop GUI, WebAssembly web app |
| `python/` | Reference implementation (Python, trimesh) |
| `tests/` | Small synthetic test model and its generator |
| `docs/images/` | Screenshots |
| `skill/` | Claude skill describing the workflow |
| `.github/workflows/` | `ci.yml` tests + Windows/Linux builds per push, `pages.yml` web app, `release.yml` binaries on `v*` tags or by hand |
