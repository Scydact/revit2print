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
  ["Clean", [["units", "Export units"], ["from_scale", "File already at 1:"], ["keep_interior", "Keep interior geometry"], ["threshold", "Exterior threshold"], ["min_feature", "Min feature"]]],
  ["Split", [["floors", "Split by floor"], ["floor_cut", "Floor cut"], ["slivers", "Floating slivers"], ["flatten", "Flatten under slabs"], ["ground_slab", "Ground slab"], ["plan_angle", "Plan rotation"], ["no_rotate", "Do not rotate 90 degrees"]]],
  ["Plates", [["optimise_plates", "Optimise plates"], ["lay_down", "Lay pieces down"], ["plate_labels", "Label pieces on the plate"], ["threemf", "3MF files"], ["exploded", "Exploded view"], ["labels", "Names in it"]]],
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
      </nav>

      <h3 id="guide-steps">Steps</h3>
      <ol>
        <li><b>Load.</b> Pick or drop a Revit STL. It is read and shown in 3D as exported (Original), at the scale you choose. Nothing is cleaned yet, and the model never leaves this computer.</li>
        <li><b>Clean.</b> Keeps what is seen from outside (and the stairs), drops parts too thin to print at your scale, and plans the cuts. You get the cleaned model in 3D, the summary and the pieces needed at each scale. No print files.</li>
        <li><b>Clean and split.</b> Also cuts the pieces, packs them on plates and writes the print files (the Files tab). The pieces and plates show first; the files follow in the background.</li>
      </ol>
      <p>Changing an option runs nothing: the results say when they are out of date, and you clean or split again. The slow part, the exterior analysis, runs once per file; changing the export units or the file's scale redoes it. While the model is read, cleaned or split, the settings are locked; Cancel stops at the next step and keeps the model loaded.</p>

      <h3 id="guide-view">3D view</h3>
      <ul>
        <li><b>Original</b>: the model as exported, every element (simplified above 2 million triangles). <b>Cleaned</b>: after Clean. <b>Exploded</b> and <b>Plates</b>: after Clean and split.</li>
        <li>Drag to turn, right-drag or two fingers to pan, wheel to zoom. Fit frames the model; Save image saves the view as a PNG.</li>
        <li><b>View cube</b> (bottom left): click a face to look at it. Beside it: the isometric view, the view menu (&#9776;) and fit (the plate in focus or a clicked piece, else everything).</li>
        <li><b>View menu</b>: outline, wireframe, x-ray, realistic view (shadows), overhangs (faces steeper than 45 degrees in red), perspective or orthographic, axes, gridlines (10 mm), focus mode (plates: only the one in focus), labels, centre of mass.</li>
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

      <h3 id="guide-export">Exporting from Revit</h3>
      <p>Export a 3D view as binary or ASCII STL. Do not merge or simplify on export: the tool relies on Revit writing each element as its own block of triangles. A model already scaled to print size also works: its scale is read from the file name (for example _1-250) or the storey height, or set it under Clean, "File already at 1:".</p>
    </div>
  );
}
