# revit2print, Python reference version

**Frozen reference, not maintained (2026-12-03).** The original implementation of the
base pipeline: clean, scale, split by bed size, shelf packing. Everything added later is in
the Rust version only (`../rust`, about 7x faster, no Python needed): printer profiles,
scale models (1:N files), plan rotation, split by floor and whole levels, floating
slivers, plate optimisation, plate labels, outline packing, 3MF files, the brim warning
and the web app. Use the Rust version; this one stays for reading the algorithms in a
short form. Run these
commands from this `python/` folder.

One command takes a Revit STL export at any unit and any scale and produces
bed-sized, ready-to-slice parts.

```
python3 revit2print.py MODEL.stl --scale 75 --bed bambu
```

## GUI (Windows, Linux, macOS)

- Windows: double-click `run_gui_windows.bat` (first run creates `.venv` and installs
  requirements; needs Python 3.10+ from python.org).
- Any OS: `python3 revit2print_gui.py`
- Standalone exe: run `build_exe_windows.bat` on a Windows PC, output in `dist\revit2print\`.

Workflow in the GUI: pick STL, set scale and bed, press **1. Check** to see size and
pieces per scale, then **2. Clean, scale and split**. Buttons open the output folder
the assembly map and the exploded view.

## 0. One-time setup

```
pip install -r requirements.txt
```

## 1. Export from Revit

- Export from a **3D view** as **binary STL**. Any unit works; the tool detects it.
- Optional but best: hide Furniture, Casework, Plumbing, Lighting, Generic Models
  and interior walls (View Filter: Walls, Function = Interior) in that view before
  export. Step 2 removes them anyway, but a lighter export is faster.
- Do not merge or "simplify" on export: the tool relies on Revit writing each
  element as its own block of triangles.

## 2. Check before printing (dry run, about 30 s)

```
python3 revit2print.py MODEL.stl --scale 75 --bed bambu --dry-run
```

Read the log:

| Line | What to check |
|---|---|
| `units:` | Detected from floor-to-floor height. Wrong? add `--units m/mm/cm/ft/in` |
| `model size at 1:N` | Final printed size in mm |
| `pieces by scale` | How many pieces each common scale needs. Pick a scale that fits your purpose with the fewest pieces |

## 3. Run

```
python3 revit2print.py MODEL.stl --scale 75 --bed bambu
```

What it does, in order:

1. **Clean.** Splits the model into Revit elements and keeps only those visible
   from outside (ray casting). Stairs are always kept. Elements thinner than
   `--min-feature` (default 0.4 mm) at print scale are dropped: glass panes,
   railings, mullions. Window openings stay as open holes.
2. **Scale.** Converts to model millimetres for the chosen scale and sits the
   model on z = 0. Rotates 90 degrees in plan if that saves pieces.
3. **Split.** Uses the minimum number of pieces for the bed. Cut positions are
   optimised to cross as few elements as possible, so cuts land on slab tops and
   in gaps between blocks. Elements that do get cut are capped (closed).
   Pieces are packed onto as few plates as possible.

Output folder `MODEL_print/`:

| File | Use |
|---|---|
| `plates/plate_NN.stl` | Slice and print these. Pieces already laid out per bed |
| `parts/PNN_xXyYzZ.stl` | Single pieces, in assembled position (reprints, custom layouts) |
| `assembly.png` | Plan and elevation map: which piece goes where, and on which plate |
| `exploded.png` | Two iso views with pieces pulled apart, one colour and label per piece |
| `clean_full.stl` | Whole cleaned model at print scale, for a visual check |
| `report.json` | Units, cuts, piece sizes, plate assignment |

## 4. Slice and assemble

- Building pieces print upright. Enable supports for cantilevered slabs and
  balconies (tree supports, build plate only where possible).
- Glue along slab lines; the cut faces are flat. Use `assembly.png` for order.

## Options

| Option | Default | When to change |
|---|---|---|
| `--bed` | `bambu` (256 cube) | `a1mini`, `mk4`, `core-one`, `xl`, `ender3`, `k1`, or `WxDxH` |
| `--margin` | 5 mm | XY space kept free per side for brim |
| `--threshold` | 0.04 | Raise if interior walls survive; lower if exterior walls in light wells disappear |
| `--min-feature` | 0.4 mm | Your nozzle width. `0` keeps everything |
| `--keep-interior` | off | Section or cutaway models |
| `--units` | auto | When detection guesses wrong |
| `--no-exploded` | off | Skip the exploded view image (saves a few seconds) |
| `--no-labels` | off | Exploded view without the P01, P02... piece labels |

## Known limits

- An STL welded into a single shell cannot be split into elements; clean it in
  Revit instead (view filters) and use `--keep-interior`.
- Stairs are detected by evenly spaced treads; ramps are not treated as stairs.
- Thin-feature removal uses each element's bounding box, so a thin element
  placed diagonally may survive. The slicer will skip it.

## Reference run

Reference model (private 7-storey building), 1:75, Bambu bed: 12.4M triangles in, 1.0M out. Units
detected as metres (3.00 m floors over 7 levels). 585 x 268 x 257 mm, so 12
pieces on 7 plates. Run time 36 s on a 2-core, 3 GB VM. At 1:100 the same
building needs only 2 pieces.
