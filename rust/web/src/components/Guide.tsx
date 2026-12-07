// The Guide tab: how to use the page, in one place, so the (?) tips can stay short. The
// option help is the same text as the CLI's (src/options.ts, generated from the core).
import { OPTION_HELP } from "../options";

/// Opens the Guide tab (from a tip's "more in the Guide" link), at a section when given.
export function openGuide(section?: string) {
  dispatchEvent(new CustomEvent("r2p-tab", { detail: "guide" }));
  if (section) setTimeout(() => document.getElementById(`guide-${section}`)?.scrollIntoView({ behavior: "smooth" }), 50);
}

const OPTIONS: [string, [string, string][]][] = [
  ["Print", [["scale", "Scale"], ["printer", "Printer"], ["bed", "Generic bed"], ["margin", "Brim margin"]]],
  ["Clean", [["units", "Export units"], ["from_scale", "File already at 1:"], ["keep_interior", "Remove interior geometry"], ["threshold", "Exterior threshold"], ["min_feature", "Min feature"], ["merge_flat", "Merge flat faces"], ["merge_flat_early", "Merge before cleaning too"]]],
  ["Split", [["floors", "Split by floor"], ["floor_cut", "Floor cut"], ["floor_shape", "Floor shape"], ["slivers", "Floating slivers"], ["flatten", "Flatten under slabs"], ["ground_slab", "Ground slab"], ["plan_angle", "Plan rotation"], ["no_rotate", "Do not rotate 90 degrees"]]],
  ["Plates", [["optimise_plates", "Optimise plates"], ["lay_down", "Lay pieces down"], ["plate_labels", "Label pieces on the plate"], ["piece_labels", "Piece numbers on the pieces"], ["threemf", "3MF files"], ["exploded", "Exploded view"]]],
];

export function Guide() {
  return (
    <div class="guide">
      <h2>Guide</h2>
      <nav class="toc">
        <a href="#" onClick={(e) => { e.preventDefault(); openGuide("steps"); }}>Steps</a>
        <a href="#" onClick={(e) => { e.preventDefault(); openGuide("view"); }}>3D view</a>
        <a href="#" onClick={(e) => { e.preventDefault(); openGuide("files"); }}>Files</a>
        <a href="#" onClick={(e) => { e.preventDefault(); openGuide("options"); }}>Options</a>
        <a href="#" onClick={(e) => { e.preventDefault(); openGuide("export"); }}>Exporting from Revit</a>
        <a href="#" onClick={(e) => { e.preventDefault(); openGuide("faq"); }}>FAQ</a>
      </nav>

      <h3 id="guide-steps">Steps</h3>
      <ol>
        <li><b>Load.</b> Pick or drop a Revit STL, or a 3MF (its objects as placed; of a Bambu Studio or OrcaSlicer project, plate 1 only for now). It is read and shown in 3D as exported (Original), at the scale you choose. Nothing is cleaned yet, and the model never leaves this computer.</li>
        <li><b>Clean.</b> Drops parts too thin to print at your scale (and, with Remove interior geometry, what is not seen from outside), and plans the cuts. You get the cleaned model in 3D and as one STL at print size (cleaned.stl, flat faces merged, in the Files tab), the summary and the pieces needed at each scale. Nothing is cut.</li>
        <li><b>Clean and split.</b> Also cuts the pieces, packs them on plates and writes the print files (the Files tab). The pieces and plates show first; the files follow in the background.</li>
        <li><b>Scale only.</b> Skips cleaning and cutting: the whole model, as loaded, at print size in one STL (scaled.stl, in the Files tab), with the preview and a warning when it is bigger than the bed. Useful to rescale a model, for example a 3MF printed at 1:100 to 1:200 (set "File already at 1:" to 100 under Clean and the scale to 200).</li>
      </ol>
      <p>Changing an option runs nothing: the results say when they are out of date, and you clean or split again. The slow part, the exterior analysis, runs once per file; changing the export units or the file's scale redoes it. While the model is read, cleaned or split, the settings are locked; Cancel stops at the next step and keeps the model loaded.</p>

      <h3 id="guide-view">3D view</h3>
      <ul>
        <li><b>Original</b>: the model as exported, every element (simplified above 2 million triangles). <b>Cleaned</b>: after Clean. <b>Exploded</b> and <b>Plates</b>: after Clean and split.</li>
        <li>Drag to turn, right-drag or two fingers to pan, wheel to zoom. Fit frames the model; Save image saves the view as a PNG.</li>
        <li><b>View cube</b> (bottom left): click a face to look at it. Beside it: the isometric view, the view menu (&#9776;) and fit (the plate in focus or a clicked piece, else everything).</li>
        <li><b>View menu</b>: outline, wireframe, x-ray, realistic view (shadows), overhangs (faces steeper than 45 degrees in red), perspective or orthographic, axes, gridlines (10 mm), focus mode (the other plates, or the pieces other than a clicked one, at 15%), labels, centre of mass.</li>
        <li><b>Section view</b> (top): the slider cuts the model from the top down (floor plans); Set viewing angle makes the cut face you; the arrow resets it.</li>
        <li><b>Plates</b>: every plate at once; click one (or use the pager) to bring it to the middle; hover a piece to see its name.</li>
        <li>The view (mode, camera, style, section) is kept in this browser.</li>
      </ul>

      <h3 id="guide-files">Files</h3>
      <ul>
        <li><b>Slicer project</b> (all_plates_orca_bambu.3mf, real printers only): every plate, opens with the printer's settings in OrcaSlicer or Bambu Studio.</li>
        <li><b>Plates</b> as 3MF (any slicer) or STL: the pieces placed on each plate. <b>Parts</b>: one STL per piece, in place.</li>
        <li><b>Images</b>: the cleaned model on the bed, the exploded view, the assembly map. <b>report.json</b>: every figure of the run.</li>
        <li>The Files tab downloads everything as one ZIP, each kind as a ZIP, or file by file.</li>
      </ul>

      <h3 id="guide-options">Options</h3>
      {OPTIONS.map(([group, list]) => (
        <div>
          <h4>{group}</h4>
          <dl>{list.map(([k, name]) => <><dt>{name}</dt><dd>{OPTION_HELP[k]}</dd></>)}</dl>
        </div>
      ))}

      <h3 id="guide-faq">FAQ</h3>
      <dl class="faq">
        <dt>It splits into more pieces than needed, but I know the piece fits the plate.</dt>
        <dd>Lower the <b>brim margin</b> (Print): it is the space kept free on every side of a piece for the slicer's brim, 2.5 mm by default, taken off the bed. At 0 to 1 mm more pieces print whole, but keep the brim that narrow in the slicer (or print without one), and pieces may sit right at the bed's edge. Also check the printer: a real printer uses its usable area (the Bambu cutter corner is left out), and keep "Do not rotate 90 degrees" off.</dd>
        <dt>Columns, walls or other parts are missing after Clean.</dt>
        <dd>With <b>Remove interior geometry</b> on (Clean), only what is seen from outside stays: turn it off, or lower the <b>exterior threshold</b>. Parts thinner than the <b>min feature</b> at your scale are dropped too: at 1:200 a 6 cm mullion is 0.3 mm. Compare the Original and Cleaned views to see what went.</dd>
        <dt>Several storeys come out as one piece.</dt>
        <dd>Turn on <b>Split by floor</b> (Split). Floors are found from large flat slab faces; the Summary lists the slabs found. A storey without a slab (a roof terrace, a void) stays with the one below.</dd>
        <dt>There are thin bars or bits of the next floor on top of a piece.</dt>
        <dd>Use <b>Floor cut: under the beams</b> (the default), so beams go up with their slab. For models remeshed in another program (wavy slab undersides), set <b>Flatten under slabs</b> to 0.2.</dd>
        <dt>The first plate is full of loose columns.</dt>
        <dd>The model has no floor at its bottom. <b>Ground slab</b> (Split) adds one under it, on auto by default: the columns print standing on it, as one piece.</dd>
        <dt>Some parts float, or need supports.</dt>
        <dd>Bits hanging under a slab end up loose under a floor cut: <b>Floating slivers</b> drops them by default. "Attach" moves them to the piece above, which then needs supports.</dd>
        <dt>A piece is hollow or open in the slicer.</dt>
        <dd>The element was not closed in the export, so its cut cannot be filled: export without merging or simplifying, and let the slicer repair the mesh. The log says how many elements were cut without caps.</dd>
        <dt>The model is the wrong size.</dt>
        <dd>Check <b>Export units</b> and <b>File already at 1:</b> (Clean): the Summary says what was detected (from the storey height or a 1:N in the file name).</dd>
        <dt>Too many plates.</dt>
        <dd>A bigger scale number (1:150 instead of 1:100) gives a smaller model; the Summary shows the pieces needed at each scale. <b>Optimise plates</b> poses pieces to need fewer supports and packs them by height.</dd>
      </dl>

      <h3 id="guide-export">Exporting from Revit</h3>
      <p>Export a 3D view as binary or ASCII STL. Do not merge or simplify on export: the tool relies on Revit writing each element as its own block of triangles. A model already scaled to print size also works: its scale is read from the file name (for example _1-250) or the storey height, or set it under Clean, "File already at 1:".</p>
    </div>
  );
}
