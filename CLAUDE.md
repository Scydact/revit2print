# revit2print: context for Claude Code

Read `NOTES.md` for the full session history, decisions and open items.

## What this is
Tool that turns Revit STL exports into 3D-printable, bed-sized parts:
clean (exterior only + stairs, drop sub-nozzle features), scale (auto units),
split (min pieces, cuts that cross fewest elements, plate packing).

## Files
- `rust/` main implementation: core crate, CLI `revit2print`, egui GUI, WASM web app (`rust/web`: Preact + TypeScript + Vite, `npm run dev`; deployed to GitHub Pages by `.github/workflows/pages.yml`). See `rust/README.md`
- `python/revit2print.py` frozen reference of the first version (not maintained; new features go to Rust only)
- `python/revit2print_gui.py` Tkinter GUI; `python/*.bat` Windows venv launcher / PyInstaller build
- `skill/revit2print/SKILL.md` Claude skill for this workflow
- `python/tools/` helpers: exploded render, stair cutaway
- `tests/models/test_house_3storey_mm.stl` small test model (Rust integration test uses it)
- `_archive/` (git-ignored) session artifacts, debug scripts, stray logs
- `tests/make_test_house.py` synthetic 3-storey house in mm (interior wall, furniture, glass, stairs)

## Run
```
cd rust && cargo build --release && cargo test --release
rust/target/release/revit2print MODEL.stl --scale 75 --bed bambu [--dry-run]
rust/target/release/revit2print-gui
pip install -r python/requirements.txt && python3 python/revit2print.py MODEL.stl --scale 75
```

## Writing preferences
- No em dashes in text. Avoid "not only... but also".
- Concise. Direct, engineering-forward titles for formal docs.
- Cite the source of facts and expected values, tagged Manual / Inferred / Online (we also used Tested).

## Notes
- Do not name helper scripts after stdlib modules (an `inspect.py` broke scipy once).
- The reference model used in NOTES.md is a private client export; it is not in the repo.
  Machine-specific notes live in `CLAUDE.local.md` (git-ignored).
