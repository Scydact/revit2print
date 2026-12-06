# revit2print: context for Claude Code

Read `NOTES.md` for the current design, defaults and open items, and `docs/HISTORY.md` for the
session history and the decisions behind them.

## What this is
Tool that turns Revit STL exports into 3D-printable, bed-sized parts:
clean (exterior only + stairs, drop sub-nozzle features), scale (auto units),
split (min pieces, cuts that cross fewest elements, plate packing).

## Files
- `rust/` main implementation: core crate, CLI `revit2print`, WASM web app (`rust/web`: Preact + TypeScript + Vite, `npm run dev`; deployed to GitHub Pages by `.github/workflows/pages.yml`), desktop app (`rust/desktop`: Tauri 2, the web page with the core native; `cargo tauri dev`). See `rust/README.md`
- Legacy code (Python version, Tkinter and egui GUIs) lives in the `legacy` branch only
- `skill/revit2print/SKILL.md` Claude skill for this workflow
- `tests/models/test_house_3storey_mm.stl` small test model (Rust integration test uses it)
- `_archive/` (git-ignored) session artifacts, debug scripts, stray logs
- `tests/make_test_house.py` synthetic 3-storey house in mm (interior wall, furniture, glass, stairs)

## Run
```
cd rust && cargo build --release -p r2p-cli && cargo test --release --workspace --exclude r2p-wasm
rust/target/release/revit2print MODEL.stl --scale 75 --bed bambu [--dry-run]
cd rust/desktop && cargo tauri dev
```

## Writing preferences
- No em dashes in text. Avoid "not only... but also".
- Concise. Direct, engineering-forward titles for formal docs.
- Cite the source of facts and expected values, tagged Manual / Inferred / Online (we also used Tested).

## Notes
- Do not name helper scripts after stdlib modules (an `inspect.py` broke scipy once).
- The reference model used in the notes is a private client export; it is not in the repo.
  Machine-specific notes live in `CLAUDE.local.md` (git-ignored).
