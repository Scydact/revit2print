// The settings form: its values (saved in this browser, exported and imported as JSON) and
// the run options they make. The keys are those of the earlier page, so settings saved or
// exported by it still load.
import { signal, computed, effect } from "@preact/signals";

export type Form = {
  scale: string; bed: string; bw: string; bd: string; bh: string; units: string; from: string;
  margin: string; sliv: string; thr: string; minf: string; pang: string;
  opt: boolean; lay: boolean; plab: boolean; pilab: string; keepint: boolean; simp: boolean; norot: boolean;
  expl: boolean; mflat: boolean; mflate: boolean; tmf: boolean; floors: string; fcut: string; fshape: string; flat: string; ground: string;
};

export const DEFAULTS: Form = {
  scale: "100", bed: "p:Bambu Lab P1S 0.4 nozzle", bw: "256", bd: "256", bh: "256", units: "auto", from: "",
  margin: "2.5", sliv: "drop", thr: "0.04", minf: "0.4", pang: "",
  opt: false, lay: true, plab: false, pilab: "off", keepint: true, simp: true, norot: false,
  expl: true, mflat: true, mflate: false, tmf: true, floors: "0", fcut: "beams", fshape: "plane", flat: "0", ground: "auto",
};

const SKEY = "revit2print-settings-v1";

function loadSaved(): Form {
  let saved: (Partial<Form> & { v2?: boolean }) | null = null;
  try { saved = JSON.parse(localStorage.getItem(SKEY) || "null"); } catch (_) { /* private mode */ }
  if (!saved) return { ...DEFAULTS };
  // 2026-12-04 the slivers default went from attach to drop: settings saved before then
  // carry the old default, not a choice
  if (!saved.v2) delete saved.sliv;
  // 2026-12-04 interior geometry is kept by default (Remove interior geometry, off): a saved
  // keepint from before then is the old default, not a choice
  if (!(saved as { v3?: boolean }).v3) delete saved.keepint;
  const f = { ...DEFAULTS };
  for (const k of Object.keys(DEFAULTS) as (keyof Form)[]) if (k in saved) (f as Record<string, unknown>)[k] = saved[k];
  return f;
}

export const form = signal<Form>(loadSaved());
effect(() => {
  try { localStorage.setItem(SKEY, JSON.stringify({ ...form.value, v2: true, v3: true })); } catch (_) { /* private mode */ }
});

export function setField<K extends keyof Form>(k: K, v: Form[K]) {
  form.value = { ...form.value, [k]: v };
}

/// false: a scale model keeps its own scale until the user types one
export const scaleTouched = signal(false);

/// The options of a run (keys as r2p_core::options::OPTIONS).
export function toOpts(f: Form, dry: boolean, scaleOnly = false) {
  const printer = f.bed.startsWith("p:") ? f.bed.slice(2) : "";
  const bed = f.bed === "custom" ? `${f.bw}x${f.bd}x${f.bh}` : printer ? "bambu" : f.bed;
  return {
    scale: +f.scale, from_scale: +f.from || 0, scale_from_file: !scaleTouched.value, bed, printer, units: f.units,
    margin: +f.margin, slivers: f.sliv, threshold: +f.thr, min_feature: +f.minf, plan_angle: f.pang === "" ? "auto" : +f.pang,
    // ?debug_crash (or ?debug_crash=oom) in the URL: a deliberate panic (or running out of
    // memory) on a pool thread, to test the crash report
    ...(typeof location !== "undefined" && new URLSearchParams(location.search).has("debug_crash") ? { debug_crash: new URLSearchParams(location.search).get("debug_crash") === "oom" ? "oom" : true } : {}),
    keep_interior: f.keepint, simplify: f.simp !== false, no_rotate: f.norot, dry_run: dry, scale_only: scaleOnly, exploded: f.expl, labels: true, threemf: f.tmf, merge_flat: f.mflat !== false, merge_flat_early: f.mflat !== false && !!f.mflate,
    optimise_plates: f.opt, lay_down: f.lay, plate_labels: f.plab, piece_labels: typeof f.pilab === "string" ? f.pilab : "off", floors: +f.floors, floor_cut: f.fcut, floor_shape: f.fshape || "plane", flatten: +f.flat || 0, ground_slab: f.ground,
  };
}
export type Opts = ReturnType<typeof toOpts>;

/// Same scaled model on the same bed: all a scale-only run depends on.
const sameScale = (a: Opts, b: Opts) => (["scale", "from_scale", "scale_from_file", "units", "bed", "printer", "margin"] as const).every((k) => a[k] === b[k]);
/// Same output files (a check and a run of the same options compare equal).
export const sameOutput = (a: Opts | null, b: Opts | null) => !!a && !!b && (a.scale_only ? sameScale(a, b) : JSON.stringify({ ...a, dry_run: 0 }) === JSON.stringify({ ...b, dry_run: 0 }));
/// Same cleaned model and cuts (the file options do not matter).
export const samePlan = (a: Opts | null, b: Opts | null) => {
  if (!a || !b) return false;
  if (a.scale_only) return sameScale(a, b);
  const strip = ({ dry_run, exploded, labels, threemf, optimise_plates, lay_down, plate_labels, piece_labels, merge_flat, ...o }: Opts) => o;
  return JSON.stringify(strip(a)) === JSON.stringify(strip(b));
};

export const opts = computed(() => toOpts(form.value, false));

export function exportSettings(model: string | null) {
  const data = { app: "revit2print", kind: "settings", version: 2, saved: new Date().toISOString(), model, form: form.value, options: opts.value };
  const u = URL.createObjectURL(new Blob([JSON.stringify(data, null, 1)], { type: "application/json" }));
  const a = document.createElement("a"); a.href = u; a.download = "revit2print_settings.json"; a.click();
  setTimeout(() => URL.revokeObjectURL(u), 1000);
}

/// Reads a settings file made by Export settings: the form it holds (unknown keys ignored,
/// missing ones at their defaults) and the model it was made for.
export async function readSettingsFile(f: File): Promise<{ form: Form; model: string | null }> {
  const d = JSON.parse(await f.text());
  if (!d || !d.form) throw new Error("not a revit2print settings file");
  const n = { ...DEFAULTS };
  for (const k of Object.keys(DEFAULTS) as (keyof Form)[]) if (k in d.form) (n as Record<string, unknown>)[k] = d.form[k];
  return { form: n, model: d.model || null };
}

export function resetSettings() {
  form.value = { ...DEFAULTS };
  scaleTouched.value = false;
}

/// Names of the settings as the panel shows them.
export const LABELS: Record<keyof Form, string> = {
  scale: "Scale 1:", bed: "Printer", bw: "Custom bed width", bd: "Custom bed depth", bh: "Custom bed height", units: "Export units",
  from: "File already at 1:", margin: "Brim margin, mm", sliv: "Floating slivers", thr: "Exterior threshold", minf: "Min feature, mm",
  pang: "Plan rotation, deg", opt: "Optimise plates", lay: "Lay pieces down", plab: "Label pieces on the plate", pilab: "Piece numbers",
  keepint: "Remove interior geometry", simp: "Simplify to print resolution", norot: "Do not rotate 90 degrees", expl: "Exploded view", tmf: "3MF files", mflat: "Merge flat faces", mflate: "Merge before cleaning too",
  floors: "Split by floor", fcut: "Floor cut", fshape: "Floor shape", flat: "Flatten under slabs (m)", ground: "Ground slab",
};

function shown(k: keyof Form, v: unknown): string {
  // the panel's box removes interior geometry: on when it is not kept
  if (k === "keepint") return v ? "off" : "on";
  if (typeof v === "boolean") return v ? "on" : "off";
  if (k === "bed") {
    const s = String(v);
    if (s.startsWith("p:")) return s.slice(2);
    if (s === "custom") return "custom size";
    return GENERIC.find((g) => g[0] === s)?.[1] ?? s;
  }
  if (k === "floors") return ({ "0": "off", "1": "every floor", "2": "every 2 floors", "3": "every 3 floors" } as Record<string, string>)[String(v)] ?? String(v);
  if (k === "pang" || k === "from") return String(v) === "" ? "auto" : String(v);
  return String(v);
}

/// What would change going from `a` to `b`: [setting, from, to] as the panel shows them.
export function formDiff(a: Form, b: Form): [string, string, string][] {
  return (Object.keys(DEFAULTS) as (keyof Form)[]).filter((k) => a[k] !== b[k]).map((k) => [LABELS[k], shown(k, a[k]), shown(k, b[k])]);
}

// ---- printers: real printers from OrcaSlicer's profiles (printers.json), and generic beds
export type Printer = { n: string; m: string; v: string; area: number[]; h: number };
export const printers = signal<Printer[]>([]);
export async function loadPrinters() {
  try { printers.value = await (await fetch("printers.json")).json(); } catch (e) { console.warn("printer list not loaded", e); }
}
export const GENERIC: [string, string, number[]][] = [
  ["bambu", "Generic 256 x 256 x 256", [256, 256, 256]], ["a1mini", "Generic 180 x 180 x 180", [180, 180, 180]],
  ["mk4", "Generic 250 x 210 x 220", [250, 210, 220]], ["core-one", "Generic 250 x 220 x 270", [250, 220, 270]],
  ["xl", "Generic 360 x 360 x 360", [360, 360, 360]], ["ender3", "Generic 220 x 220 x 250", [220, 220, 250]],
];

/// Bed size of the form's printer or bed, mm (the printer's printable area: a rough figure
/// for the estimate before a check; the run uses the core's exact usable bed).
export function bedSize(f: Form): number[] | null {
  if (f.bed === "custom") return [+f.bw, +f.bd, +f.bh];
  if (f.bed.startsWith("p:")) {
    const p = printers.value.find((x) => x.n === f.bed.slice(2));
    return p ? [p.area[2] - p.area[0], p.area[3] - p.area[1], p.h] : null;
  }
  const g = GENERIC.find((x) => x[0] === f.bed);
  return g ? g[2] : null;
}
