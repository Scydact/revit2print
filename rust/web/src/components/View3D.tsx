// The 3D tab: the Viewer (three.js) and its controls. The engine's `view` signal says what
// there is to show; the viewer keeps the mode, cameras and section in this browser.
import { useEffect, useRef, useState } from "preact/hooks";
import { useSignalEffect } from "@preact/signals";
import { Viewer, type Mode, type Style } from "../viewer";
import { view, sourceName } from "../engine";
import { form } from "../settings";
import { Welcome } from "./Welcome";

const MODES: [Mode, string, string][] = [
  ["original", "Original", "The model as exported, every element, before cleaning; it follows the scale setting at once"],
  ["model", "Cleaned", "The cleaned model at print size, from the last Clean or Clean and split"],
  ["exploded", "Exploded", "The pieces of the last run, pulled apart"],
  ["plates", "Plates", "The plates of the last run, as printed"],
];

export function View3D() {
  const host = useRef<HTMLDivElement>(null);
  const [v, setV] = useState<Viewer | null>(null);
  const [, tick] = useState(0);
  useEffect(() => {
    const viewer = new Viewer(host.current!);
    viewer.onChange = () => tick((n) => n + 1);
    setV(viewer);
    return () => viewer.dispose();
  }, []);
  // new data for the view (each part only when it changed)
  const last = useRef<{ raw?: unknown; model?: unknown; pieces?: unknown }>({});
  useSignalEffect(() => {
    const d = view.value;
    if (!v) return;
    const l = last.current;
    if (d.raw !== l.raw) { v.setOriginal(d.raw?.mesh ?? null, d.raw?.info ?? null, d.raw?.name ?? "", +form.peek().scale); l.raw = d.raw; }
    if (d.model !== l.model) { v.setModel(d.model?.mesh ?? null, d.model?.report ?? null); l.model = d.model; }
    if (d.pieces !== l.pieces) { v.setPieces(d.pieces ?? null); l.pieces = d.pieces; }
  });
  // the original model follows the scale at once
  useSignalEffect(() => { const s = +form.value.scale; if (v) v.setScale(s); });

  if (v && !v.ok) return (
    <div>
      {!view.value.raw && <Welcome onPick={() => document.getElementById("file")?.click()} />}
      <p class="empty">The 3D view needs WebGL, which this browser has turned off. The cleaned model, exploded view and assembly map are in the Images tab.</p>
    </div>
  );
  const shown = v?.shown() ?? null;
  const sec = v?.state.section;
  return (
    <div>
      <div class="v3bar" style={{ display: shown ? "flex" : "none" }}>
        <span class="seg">
          {MODES.map(([m, t, title]) => <button class={shown === m ? "on" : ""} disabled={!v?.has[m]} title={title} onClick={() => v?.setMode(m)}>{t}</button>)}
        </span>
        {shown === "exploded" && <label class="v3ctl">Explode <input type="range" min="0" max="1.5" step="0.05" value={v!.state.explode} onInput={(e) => v!.setExplode(+e.currentTarget.value)} /></label>}
        {shown === "plates" && (
          <span class="v3ctl">
            <button aria-label="Previous plate" onClick={() => v!.setPlate(v!.state.plate - 1)}>&lsaquo;</button>
            <span>{`Plate ${v!.state.plate} of ${v!.plateNames.length}: ${v!.plateNames[v!.state.plate - 1] || ""}`}</span>
            <button aria-label="Next plate" onClick={() => v!.setPlate(v!.state.plate + 1)}>&rsaquo;</button>
          </span>
        )}
        {shown && shown !== "plates" && sec && (
          <span class="v3ctl" title="Cuts the view with a plane across X, Y or Z: Z gives a floor plan; Flip shows the other side">Section
            <select value={sec.axis} onChange={(e) => v!.setSection({ axis: e.currentTarget.value as "" })}>
              <option value="">off</option><option value="x">X</option><option value="y">Y</option><option value="z">Z</option>
            </select>
            <input type="range" min="0" max="1" step="0.005" value={sec.pos} disabled={!sec.axis} onInput={(e) => v!.setSection({ pos: +e.currentTarget.value })} />
            <label class="v3ctl"><input type="checkbox" checked={sec.flip} disabled={!sec.axis} onChange={(e) => v!.setSection({ flip: e.currentTarget.checked })} /> flip</label>
          </span>
        )}
        {v && (
          <span class="v3ctl" title="How surfaces are drawn: shaded; shaded with sharp edges outlined; wireframe (every triangle); x-ray (see-through, to see inside)">
            Style
            <select value={v.state.style} onChange={(e) => v.setStyle(e.currentTarget.value as Style)}>
              <option value="shaded">shaded</option><option value="edges">shaded + edges</option>
              <option value="wireframe">wireframe</option><option value="xray">x-ray</option>
            </select>
            <label class="v3ctl" title="A fixed sun casting shadows on the model and on a ground under it (shaded styles)">
              <input type="checkbox" checked={v.state.shadows} disabled={v.state.style === "wireframe" || v.state.style === "xray"} onChange={(e) => v.setShadows(e.currentTarget.checked)} /> shadows
            </label>
          </span>
        )}
        <button title="Frame the model" onClick={() => v?.frame()}>Fit</button>
        <button title="Save this view as a PNG" onClick={() => v?.saveImage(sourceName.value || "model")}>Save image</button>
        <span class="mode">drag to turn, right-drag or two fingers to pan, wheel to zoom</span>
      </div>
      <div id="v3host" ref={host} style={{ display: shown ? "block" : "none" }} />
      {!shown && <Welcome onPick={() => document.getElementById("file")?.click()} />}
    </div>
  );
}
