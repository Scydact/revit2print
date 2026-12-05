# revit2print

Turn a Revit STL export into cleaned, scaled, bed-sized parts ready to slice.

1. **Clean.** Keeps only what is visible from outside (plus stairs). Interior walls,
   furniture and features too thin to print at the chosen scale are dropped.
2. **Scale.** Detects the export units and scales to the architectural scale you pick (1:75, 1:100...).
3. **Split.** Uses the fewest pieces that fit your printer. Cut planes go where they cross the fewest
   elements (usually slab tops and gaps between blocks), and cut faces are closed. Pieces are packed onto as few plates as possible.

Output: STL and 3MF plates, a single 3MF project with every plate for OrcaSlicer and
Bambu Studio, separate parts, an assembly map, an exploded view and a JSON report.

Also: open a **3MF** (its objects as placed; plate 1 of a Bambu Studio or OrcaSlicer project
for now), and **Scale only**: the whole model at print size as one STL, nothing cleaned or cut
(web page and command line, `--scale-only`).

![Exploded view of the synthetic test house at 1:25, split into 16 pieces](docs/images/exploded_test_house.png)

## Use it

| Way | How |
|---|---|
| **In the browser** | Open the GitHub Pages site of this repository. It runs fully offline in WebAssembly, and the model never leaves your computer. |
| **Desktop app** | Windows: download `revit2print-gui.exe` from Releases. Linux: build from source (below). |
| **Command line** | `revit2print MODEL.stl --scale 75 --printer "Bambu Lab P1S"` (Releases, or build from source) |

Windows and Linux builds of the CLI and the desktop app come from GitHub Actions: tagged
versions on the Releases page, and a build of every commit under Actions > CI > the run >
Artifacts (kept 30 days).

Workflow: choose the STL and it is analysed right away. Change scale, bed or options and
the piece counts update live. Then press **2. Clean, scale and split** and collect the files.
Hover over or read the hint under any option for help. The web page and the desktop app
remember your options (Reset settings brings back the defaults).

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
| `all_plates_orca_bambu.3mf` | Only with a real printer: every plate in one project that opens with that printer's settings in OrcaSlicer or Bambu Studio. Over 36 plates (the most those slicers open) it is split: `all_plates_orca_bambu_01-36.3mf`, `_37-72`, ... |
| `parts/PNN_xXyYzZ.stl` | Single pieces in assembled position (reprints, custom layouts) |
| `assembly.png` | Plan and elevation: which piece goes where and on which plate |
| `exploded.png` | The pieces pulled apart, one colour each |
| `clean_full.stl` | Whole cleaned model at print scale, for a visual check |
| `report.json` | Units, cuts, piece sizes, plate assignment, cut quality check |

Slicing tips: print pieces upright, enable supports for cantilevered slabs and balconies,
and keep the brim margin at least as wide as any skirt or brim your slicer adds. The
all-plates project (OrcaSlicer, Bambu Studio) does this per piece: pieces near the bed edge
get a brim that stays on the bed, labels get no brim or supports, and pieces carrying
floating slivers get supports.

## Options

| Option | Default | When to change |
|---|---|---|
| `--scale` | (required) | Scale denominator: 75 means 1:75 |
| `--printer` | none | A real printer from OrcaSlicer's profiles (408 models, `--list-printers [text]`), e.g. `"Bambu Lab P1S"`. Sets the bed (minus no-go zones such as the Bambu cutter corner) and enables the all-plates 3MF |
| `--bed` | `bambu` (256 cube) | Generic bed instead of a printer: `a1mini`, `mk4`, `core-one`, `xl`, `ender3`, `k1`, or `WxDxH` in mm. No all-plates 3MF |
| `--units` | auto | When the detected units are wrong (`m mm cm ft in`) |
| `--margin` | 2.5 mm | XY space kept free per side for brim or skirt; a warning names plates with pieces within 5 mm of the bed edge |
| `--threshold` | 0.04 | Raise if interior walls survive; lower if exterior walls in light wells disappear |
| `--min-feature` | 0.4 mm | Your nozzle width; `0` keeps everything |
| `--remove-interior` | off | Keep only what is seen from outside (plus stairs and columns); off keeps interior walls and furniture (with `--floors`, floor-plan cross-sections). Too-thin parts are removed either way |
| `--no-rotate` | off | Do not turn the model 90 degrees in plan |
| `--floors N` | off | Split by floor: one piece per N storeys, for a lift-off model. X/Y cuts for the bed still apply |
| `--slivers` | `attach` | Bodies left touching only a cut above them (beam drops under a slab) would print in mid-air: `attach` moves them to the piece above (dropped if that piece would no longer fit), `drop` removes them, `keep` leaves them. A warning says when there are any |
| `--floor-cut` | `beams` | `beams`: cut under the beams below each slab (its underside where there are none), so each storey ends in columns and walls; on masonry, lintels can read as beams, so use `auto` or `under` there. `auto`: per floor, under the beams of a frame (where that leaves less overhang), else under the slab. `under`: cut under each slab, so a piece carries its floor and the storey below is open on top (beams under the slab stay with the storey below). `beams`: for frame models, cut under the beams, so each storey ends in columns with nothing across their tops. `top`: cut on slab tops |
| `--no-exploded`, `--no-labels`, `--no-3mf` | off | Skip outputs |
| `--dry-run` | off | Report only |

## Build from source

```
cd rust
cargo build --release            # target/release/revit2print and revit2print-gui
cargo test --release
```

Web app, Windows cross-compiling and developer notes: [rust/README.md](rust/README.md).
The original Python implementation, frozen and not maintained, is in [python/](python/README.md). Design notes and
test results are in [NOTES.md](NOTES.md).

## Known limits

- Split by floor finds storeys from large flat slab faces (at least 15% of the plan area).
  Split-level or sloped floors are not detected. Floor mode is only in the Rust version.

- An STL welded into one shell cannot be split into elements. Clean it in Revit
  instead (view filters); leave `--remove-interior` off.
- Stairs are found by evenly spaced treads; ramps are not treated as stairs.
- Thin-feature removal uses each element's bounding box.

## Repository layout

| Path | What |
|---|---|
| `rust/` | Main implementation: core library, CLI, desktop GUI, WebAssembly web app |
| `python/` | Frozen reference of the first version (Python, trimesh), not maintained |
| `tests/` | Small synthetic test model and its generator |
| `docs/images/` | Screenshots |
| `skill/` | Claude skill describing the workflow |
| `.github/workflows/` | `ci.yml` tests + Windows/Linux builds per push, `pages.yml` web app, `release.yml` binaries on `v*` tags or by hand |

## License

[GNU Affero General Public License v3.0 or later](LICENSE) (AGPL-3.0-or-later).
The printer list (`rust/core/src/printers.json`) is derived from the printer profiles of
[OrcaSlicer](https://github.com/OrcaSlicer/OrcaSlicer), which are also AGPL-3.0.
`rust/web/coi-serviceworker.js` is [coi-serviceworker](https://github.com/gzuidhof/coi-serviceworker)
0.1.7 by Guido Zuidhof and contributors, MIT licence (header kept in the file); it gives the web
app cross-origin isolation, and so threads, on GitHub Pages.
`rust/web/vendor/three/` is [three.js](https://threejs.org) r160 (the core module and OrbitControls),
MIT licence (`rust/web/vendor/three/LICENSE`), for the web app's 3D view.
