# Handoff: piece numbers on the pieces (2026-12-06, implemented on this branch)

Branch `feature/piece-labels-inside`, cut from `main` at v0.3.2. Implemented and tested (see
Status below); the original design follows it. Delete this file when the feature is merged
(record the outcome in `docs/HISTORY.md`).

## Status (2026-12-06)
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
- Not done: OrcaSlicer check of a labelled 3MF by hand; the user's PROYECTO KYLIE model is
  not on this machine.

## Request (user, 2026-12-06)
A new option: each piece carries its own name (P01, P02...) on an **inside floor or wall** of
the piece, when it fits. Hidden once the model is assembled; readable while sorting pieces.

## What exists (Manual: read in the code)
- Plate labels only (`plate_labels`, `--plate-labels`): `core/src/pipeline/plating.rs` puts a
  separate one-layer 3MF object beside the piece or in a free spot of its outline.
  Nothing is ever put on the piece itself.
- Text mesh: `core/src/plates.rs` `label_tris(text)`: 8x8 bitmap font, `LABEL_PX` 0.8 mm
  pixels, `LABEL_H` 0.2 mm high, closed, min corner at the origin, text in the XY plane
  reading from above. "P01" is 19.2 x 6.4 mm. A free-spot search in a raster with prefix sums
  is in `label_spot` (same file): reusable pattern for the rectangle search.
- Piece names: `output::write_parts` names pieces `P{k+1:02}` over the non-empty cells in
  `grid.cells` order (empty cells skipped). A label stage must number the same way.
- Stage order in `pipeline/mod.rs` `run_staged`: `cut_pieces` -> `slivers` -> `write_parts`
  -> `plating::plates` -> `write_plates`. Pieces are in assembly position (model mm) until
  `plates` poses and turns them.
- Ray casting: `core/src/bvh.rs` `Bvh::build(&Mesh)`, `hit_within(o, d, tmax)`,
  `occluded(o, d)`. Build a `Mesh` from a triangle soup (p = vertices, f = 0,1,2...).
- Options: `core/src/options.rs` (field, default, setter arm, `OPTIONS` entry with `switch`);
  `R2P_UPDATE=1 cargo test` regenerates `rust/web/src/options.ts`. Page: checkbox in
  `web/src/components/Settings.tsx` (see `plab` / `Chk`), form key in `web/src/settings.ts`
  (`toOpts`, and `strip` if it must not affect the plan), `Help.tsx`, `Guide.tsx` list.
  `web/src/native.ts` and `worker.ts` also destructure the output-only options.

## Proposed design (Inferred, not tested)
1. New stage `pipeline/piece_labels.rs`, run after `slivers` and before `write_parts`, when
   the option is on: it appends each label's triangles to `piece_tris[id]`. Then parts/,
   plates, 3MF, posing, the exploded view and the 3D view all carry it with no other change.
2. Raised text (emboss), not engraved: engraving needs mesh booleans. Height about 0.4 mm
   (two layers), sunk 0.02 mm into the face so slicers fuse it (a separate closed shell
   inside the piece's mesh; check OrcaSlicer and Bambu Studio treat it as one part).
   Generalise `label_tris` to take the height.
3. Candidate faces per piece: coplanar groups of triangles (key: normal class and plane
   offset rounded to 0.05 mm). Floors: normal within about 1 deg of +z. Walls: horizontal
   normal (|nz| < 0.02); text upright (v = +z, u = v x n, so u x v = n and it reads
   correctly from in front). No ceilings (text would hang upside down).
4. Per candidate, rasterise the group in its plane (cell 0.4 mm, cap the cell count), keep
   cells whose centre is on the face and whose ray along n is free for 1 mm in the piece's
   own BVH (room for the text). Find a rectangle of label size plus a 1 mm margin, free
   (prefix sums); floors try 0 and 90 deg.
5. "Inside": a ray along n from the spot, against a BVH of the **whole** model (all pieces in
   assembly position), must hit something (a ceiling over a floor, an opposite wall in front
   of a wall). Exterior faces see the sky and are skipped.
6. Never on a cut face: a top cap of a piece is an upward face too, and the piece above sits
   on it. Rays cannot tell it (the other piece's cap is coplanar). Exclude candidate planes
   that lie on a cut plane of the grid (z layer edges; x/y edges of the piece's layer). Read
   `Grid` in `pipeline/layout.rs` first. With `floor_shape` "slabs" cuts are not planes:
   check what it does before relying on this.
7. Preference: floors before walls, then the largest face. A piece with no spot gets no
   label; log "piece labels: N of M pieces labelled (F on a floor, W on a wall)" and add a
   report field, like the plate labels.
8. Option: `piece_labels`, CLI `--piece-labels`, off by default, page checkbox "Label pieces
   inside (floor or wall)" next to "Label pieces on the plate". Both may be on.

## Tests to write
- Unit: a box room (floor, four walls, open top) gets a floor label; an open slab with
  nothing above gets none (exterior); a piece whose only upward face is its cut top gets
  none.
- Integration (`core/tests/pipeline.rs`): test house with `--floors 1 --piece-labels`: every
  storey piece labelled, pieces still closed, no label on a cut plane.
- Real models (`R2P_REAL_MODELS`, see `tests/models/real/README.md`): d8, ESTRUCTURAL; the
  user's PROYECTO KYLIE (in their Downloads, not in the repo) split by floor.
- Open the plate 3MF in OrcaSlicer: label fused, no non-manifold warning.

## Open questions for the user
- Text height: 0.8 mm pixels (6.4 mm tall) is readable but may not fit small pieces at small
  scales; a smaller font (0.6 mm pixels, 1.5 nozzle widths) as a fallback?
- Raised 0.4 mm is fine on a hidden floor; on a wall that another piece slides against when
  assembled it may clash (the "inside" ray only checks straight out from the face).
