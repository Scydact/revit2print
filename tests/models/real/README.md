# Real models for the regression tests

`rust/core/tests/real_models.rs` runs these files with the settings that once broke them.
A file that is not here is skipped, so a case starts running in CI once its model is added.
Only add a model with its owner's written approval to publish it.

| File | Source | Regressions it covers |
|---|---|---|
| `d8.stl` | student model, remeshed, 1:250 (run as `d8_1-250.stl`) | film of the next floor on piece tops; floating slivers lifting floors |
| `ESTRUCTURAL.stl` | student model, Vectorworks frame, mm | tower floors not found as slabs; thin strips; basement columns cleaned away; loose columns (ground slab); hollow braces |
| `reference.stl` | private client model: never committed (local runs only) | top level overlapping the levels below; X cut through the staircase |

Local runs: point `R2P_REAL_MODELS` at a folder with these names (links are fine; an absolute path, since tests run from the crate folder):

```bash
R2P_REAL_MODELS=/path/to/models cargo test --release --test real_models
```
