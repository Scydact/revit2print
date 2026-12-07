// Results: the Summary, Images and Log tabs.
import { useEffect, useRef } from "preact/hooks";
import { checkResult, runResult, previewUrl, logLines, error, info, estimate, writing, mb } from "../engine";
import { opts, samePlan, sameOutput, form } from "../settings";
import type { Report } from "../types";
import { Empty, StepButton } from "./Empty";
import { RELEASES } from "./About";
import { isNative } from "../native";

/// Over this many triangles the page suggests the desktop app (a browser page has 4 GB at
/// most; Tested: a 30M-triangle export reached 3 GB of it and 7.6 GB for the whole tab)
const BIG_TRIS = 5_000_000;

function BigModel() {
  const i = info.value;
  if (isNative || !i || i.triangles <= BIG_TRIS) return null;
  return (
    <p class="banner warn">Big model ({(i.triangles / 1e6).toFixed(1)} million triangles): in a browser it may run out of memory
      (a page gets 4 GB at most, however much the PC has) and runs slower. The <a href={RELEASES} target="_blank" rel="noopener">desktop
      app</a> has no such limit. Here, keep <i>Simplify to print resolution</i> on (Clean tab).</p>
  );
}

const planText = (p: Report["plan_rotation"]) => !p ? "" : p.source === "auto"
  ? `${p.deg ? `turned ${p.deg} deg` : "not turned"} (main walls at ${p.detected_deg} deg, ${p.method}${p.method === "walls" ? `, ${Math.round((p.confidence || 0) * 100)}% agree` : ""})`
  : p.source === "off" ? "off" : `turned ${p.deg} deg (given)`;

export function Summary() {
  const c = checkResult.value, i = info.value, e = estimate.value;
  const err = error.value;
  if (!c) {
    return (
      <div>
        {err && <p class="hint err">{err}</p>}
        <BigModel />
        {i ? (
          <table><tbody>
            <tr><th>Model as loaded</th><td>{i.triangles.toLocaleString()} triangles, {i.elements} elements, {i.stairs} stairs</td></tr>
            <tr><th>Units</th><td>{i.unit}: {i.why}</td></tr>
            <tr><th>Size</th><td>{i.size_m.map((x) => x.toFixed(2)).join(" x ")} m{e ? `; at 1:${form.value.scale} about ${e.size.map((x) => x.toFixed(0)).join(" x ")} mm` : ""}</td></tr>
            {e && <tr><th>Pieces, rough</th><td><b>about {e.pieces}</b> from the model's box on this bed{+form.value.floors > 0 ? " (split by floor adds a piece per storey)" : ""}. <StepButton step="clean" /> for the real count.</td></tr>}
          </tbody></table>
        ) : <Empty lines={[["pick", "shows its size and a rough piece count."], ["clean", "gives the real figures."]]} />}
      </div>
    );
  }
  const rep = c.r.report, dry = !rep.parts;
  if (rep.scale_only) {
    const stale = !samePlan(c.opts, opts.value);
    return (
      <div>
        {err && <p class="hint err">{err}</p>}
        {stale && <p class="banner warn">Scale or bed changed since this: scale again to update it.</p>}
        <table><tbody>
          <tr><th>Model at {rep.scale}</th><td>{(rep.model_size_mm || []).join(" x ")} mm, the whole model as loaded (nothing cleaned or cut)</td></tr>
          <tr><th>Units</th><td>{rep.units ? `${rep.units.unit}: ${rep.units.reason}` : ""}</td></tr>
          <tr><th>Bed</th><td>{rep.printer ? rep.printer + ", usable " : "generic "}{(rep.bed_mm || []).join(" x ")} mm: {rep.fits_bed ? "fits in one piece" : <b>too big for it</b>}</td></tr>
          <tr><th>File</th><td>scaled.stl, {(rep.triangles || 0).toLocaleString()} triangles (the Files tab)</td></tr>
        </tbody></table>
        {(rep.warnings || []).map((w) => <p class="hint err">{w.message}</p>)}
        <p class="hint">Scaled in {c.r.total.toFixed(1)} s. Clean and split makes print pieces instead.</p>
      </div>
    );
  }
  const cur = rep.scale;
  const cuts = rep.cuts_mm ? (["x", "y", "z"] as const).map((a) => `${a}: ${rep.cuts_mm![a].length ? rep.cuts_mm![a].join(", ") : "none"}`).join("; ") : "";
  const stale = !samePlan(c.opts, opts.value);
  const po = rep.plate_optimisation;
  return (
    <div>
      {err && <p class="hint err">{err}</p>}
      <BigModel />
      {stale && <p class="banner warn">Settings changed since this {dry ? "clean" : "split"}: clean or split again to update it.</p>}
      <table><tbody>
        <tr><th>Model at {cur}</th><td>{(rep.model_size_mm || []).join(" x ")} mm{rep.rotated_90 ? " (rotated 90 deg)" : ""}</td></tr>
        <tr><th>Units</th><td>{rep.units ? `${rep.units.unit}: ${rep.units.reason}` : ""}</td></tr>
        <tr><th>Plan rotation</th><td>{planText(rep.plan_rotation)}</td></tr>
        <tr><th>Bed</th><td>{rep.printer ? rep.printer + ", usable " : "generic "}{(rep.bed_mm || []).join(" x ")} mm</td></tr>
        {rep.simplify && <tr><th>Print resolution</th><td>{rep.simplify.triangles_in ? `${rep.simplify.triangles_in.toLocaleString()} -> ` : ""}{rep.simplify.triangles.toLocaleString()} triangles, detail under {rep.simplify.cell_mm} mm (real) merged{rep.simplify.elements_left_out ? `; ${rep.simplify.elements_left_out} elements smaller than that left out` : ""}</td></tr>}
        {rep.merge_flat_early && <tr><th>Flat faces, before cleaning</th><td>{rep.merge_flat_early.triangles_in ? `${rep.merge_flat_early.triangles_in.toLocaleString()} -> ` : ""}{rep.merge_flat_early.triangles.toLocaleString()} triangles</td></tr>}
        <tr><th>Elements kept</th><td>{rep.clean.elements_out} of {rep.clean.elements_in} ({rep.clean.stairs_kept} stairs, {rep.clean.thin_dropped} too thin)</td></tr>
        {rep.cleaned_triangles !== undefined && <tr><th>File</th><td>cleaned.stl, {rep.cleaned_triangles.toLocaleString()} triangles{rep.merge_flat_cleaned ? ` (flat faces merged from ${rep.merge_flat_cleaned.triangles_in.toLocaleString()})` : ""}: the Files tab</td></tr>}
        <tr><th>Pieces</th><td><b>{dry ? rep.pieces : `${rep.parts!.length} on ${rep.plates} plate(s)`}</b>
          {rep.packing && rep.packing.used !== "boxes" ? ` (packed by ${rep.packing.used}; by boxes: ${rep.packing.by_boxes} plates)` : ""}
          {po ? <>; optimised: {po.pieces_turned} turned, supports {po.support_cm2_upright} cm<sup>2</sup> upright, {po.support_cm2_printed} cm<sup>2</sup> as printed{po.plates_all_upright !== po.plates ? `; all upright: ${po.plates_all_upright} plates` : ""}</> : null}</td></tr>
        <tr><th>Cuts, mm</th><td>{cuts}</td></tr>
        {rep.floors && <tr><th>Floors</th><td>{rep.floors.slabs_mm.length} slab(s) found; floor cuts at {rep.floors.floor_cuts_mm.length ? rep.floors.floor_cuts_mm.join(", ") : "none"} mm ({rep.floors.cut_at}){rep.whole_levels ? `; ${rep.whole_levels.length} of ${rep.floors.floor_cuts_mm.length + 1} levels print whole${rep.whole_levels.some((w) => w.turn_deg) ? " (some turned on the plate)" : ""}` : ""}</td></tr>}
      </tbody></table>
      {(rep.warnings || []).map((w) => <p class="hint err">{w.message}</p>)}
      <p class="mode" style="margin:12px 0 4px">Pieces needed per scale (on this bed)</p>
      <div class="scroll"><table><tbody><tr>{Object.entries(rep.pieces_by_scale || {}).map(([k, v]) => <td class={k === cur ? "cur" : ""}>{k}<br /><b>{v}</b></td>)}</tr></tbody></table></div>
      <p class="hint">{dry ? `Cleaned in ${c.r.total.toFixed(1)} s.` : ""} Clean and split makes the print files.</p>
    </div>
  );
}

/// The images: the cleaned model on the bed (after a check), and the exploded view and
/// assembly map (after a run), each with a heading.
export function Images() {
  const u = previewUrl.value, r = runResult.value;
  const imgs: [string, string, string][] = [];
  if (u) imgs.push(["Cleaned model on the bed", "The cleaned model at print size next to the printer's usable bed, with a scale bar (real metres and printed mm).", u]);
  const names: Record<string, [string, string]> = {
    "exploded.png": ["Exploded view", "Two views of the pieces pulled apart along their cuts, one colour each, with their names."],
    "assembly.png": ["Assembly map", "The piece boxes in plan (blue) and elevation (red): where each piece goes."],
  };
  (r?.imageNames || []).forEach((k, i) => { const n = names[k]; if (n && r!.images[i]) imgs.push([n[0], n[1], r!.images[i]]); });
  if (!imgs.length) return <Empty lines={[["clean", "shows the cleaned model on the printer bed."], ["split", "adds the exploded view and the assembly map."]]} />;
  return (
    <div id="imgs">
      {imgs.map(([t, d, src]) => (
        <figure>
          <figcaption>{t}<small>{d}</small></figcaption>
          <img src={src} alt={t} />
        </figure>
      ))}
    </div>
  );
}

export function Log() {
  const ref = useRef<HTMLPreElement>(null);
  const lines = logLines.value;
  useEffect(() => { if (ref.current) ref.current.scrollTop = 1e9; }, [lines.length]);
  return <pre id="log" ref={ref}>{lines.length ? lines.map((l) => (l.startsWith("ERROR") ? <span class="err">{l + "\n"}</span> : l + "\n")) : "Pick a Revit STL: it is read and shown in 3D; Clean cleans it and plans the cuts."}</pre>;
}
