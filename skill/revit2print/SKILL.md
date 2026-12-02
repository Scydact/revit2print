---
name: revit2print
description: Prepare a Revit STL export for 3D printing at an architectural scale - keep exterior only, detect units, scale, and split into bed-sized parts and plates.
---

# revit2print: Revit STL to bed-sized print parts

Use when the user has a Revit (or other BIM) STL export they want to 3D print at
a scale such as 1:75 or 1:100, especially when it does not fit the printer bed or
has interior walls and furniture they want removed.

## Tool

Rust CLI `revit2print` (build in `rust/`, or a release binary) is the main tool; same
options as the Python reference `python/revit2print.py` (`pip install -r python/requirements.txt`).
Web app: the GitHub Pages site of this repo runs the same pipeline in the browser.

## Steps

1. Locate the STL. Large exports (hundreds of MB) must be processed where the
   file is; do not copy them around.
2. Dry run first and report the size and the pieces-per-scale table:
   `revit2print MODEL.stl --scale N --bed PRESET --dry-run` (or `python3 python/revit2print.py ...`)
   Suggest a scale with fewer pieces if it suits the user (for example 1:100
   versus 1:75 can be 2 versus 12 pieces).
3. Full run with the chosen scale and bed. Output goes to `MODEL_print/` unless
   `--out` is given.
4. Verify before handing over:
   - every part size in `report.json` is within bed minus 2 x margin (XY) and bed height (Z)
   - render or open `assembly.png`; check stairs and exterior walls survived
   - if interior walls survived raise `--threshold`; if light-well or courtyard
     walls vanished lower it (0.02 to 0.10 range)
5. Deliver: plates folder, assembly map, and notes on supports (cantilevers,
   balconies) and thin strips.

## Key facts

- Units auto-detected from floor-to-floor height (2.4 to 6.0 m). Override with `--units`.
- Elements = welded components split at file-order runs (Revit writes one element
  at a time). Edge-based splitting does not work on Revit meshes.
- Exterior test: fraction of open sky each element's surface sees (ray casting).
- Stairs: kept when an element has 8+ evenly spaced tread levels over 1.5 m.
- Thin features under `--min-feature` mm (nozzle width) at print scale are dropped.
- Cut planes: dynamic programming over candidate positions, minimising elements
  crossed; cut elements are capped with trimesh slice_plane.
- Real printers: `--printer "Bambu Lab P1S"` (OrcaSlicer profiles, `--list-printers`) sets
  the bed and enables all_plates_orca_bambu.3mf; generic `--bed` beds do not get that file.
- Split by floor (Rust `revit2print --floors N [--floor-cut under|top]`): one piece per N
  storeys for lift-off models; default cut under each slab so pieces stand on their floor.
  Hidden floor slabs are kept in this mode.
- Peak memory around 2.4 GB for a 12M-triangle export.

## User preferences for output text

No em dashes. Tag facts and expected values by source: Manual, Inferred, Online, or Tested.
