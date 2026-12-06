// The engine: the worker running the WASM pipeline, and the state of the page around it
// (loaded model, check and run results, steps and progress, log). Components read the
// signals; actions are `pickFile`, `check`, `run`, `scaleOnly`, `cancel`.
import { signal, computed, batch } from "@preact/signals";
import type { Src, ModelInfo, RawMesh, RunResult } from "./types";
import { form, toOpts, scaleTouched, bedSize, type Opts } from "./settings";
import { isNative, NativeWorker, nativeCancel, saveOutputsNative } from "./native";
import { zipBlob, save } from "./zip";

export type Phase = "idle" | "loading" | "checking" | "running";

/// What the 3D view shows; set by the engine, read by the viewer (see View3D).
export type ViewData = { raw?: { mesh: RawMesh; info: ModelInfo; name: string }; simplified?: RawMesh; model?: { mesh: RawMesh; report: RunResult["report"] }; pieces?: RunResult };

export const src = signal<Src | null>(null);
export const phase = signal<Phase>("idle");
/// the print files are being written in the background (after a run's pieces are shown)
export const writing = signal(false);
export const info = signal<ModelInfo | null>(null);
export const checkResult = signal<{ r: RunResult; opts: Opts } | null>(null);
export const runResult = signal<{ r: RunResult; opts: Opts; root: string; images: string[]; imageNames?: string[]; done: boolean } | null>(null);
export const previewUrl = signal<string | null>(null);
export const logLines = signal<string[]>([]);
export const error = signal<string | null>(null);
export const workerMode = signal("");
export const view = signal<ViewData>({});

// ---- steps and progress
export type StepKey = "read" | "weld" | "prepare" | "analyse" | "clean" | "plan" | "cut" | "plates" | "files";
export const STEP_NAMES: Record<StepKey, string> = { read: "Read", weld: "Weld", prepare: "Prepare", analyse: "Exterior", clean: "Clean", plan: "Plan cuts", cut: "Cut", plates: "Plates", files: "Files" };
const UNITS: Partial<Record<StepKey, string>> = { analyse: "elements", plan: "layouts", cut: "elements", plates: "steps", files: "files" };
const BY_ID: (StepKey | null)[] = [null, "analyse", "clean", "plan", "cut", "plates", "files"];
// log lines that end a step (the worker's log is the only signal in the single-thread build)
const ENDS: [StepKey, RegExp][] = [
  ["analyse", /exterior: |exterior analysis reused|stairs kept/],
  ["clean", /kept \d+ elements/],
  ["plan", /^\[[ \d.]+s\] z: |dry run, report written|needs about/],
  ["cut", /cut check:/],
  ["plates", /\d+ pieces on \d+ plate/],
];
export type StepState = { key: StepKey; state: "" | "run" | "done" | "fail"; time?: string; detail?: string; frac?: number };
export const steps = signal<StepState[]>([]);
export const stepNote = signal("");
let stepT0 = 0;

function stepsStart(keys: StepKey[]) {
  stepT0 = performance.now();
  steps.value = keys.map((key, i) => ({ key, state: i === 0 ? "run" : "" }));
  stepNote.value = "";
}
const elapsed = () => ((performance.now() - stepT0) / 1000).toFixed(1) + " s";
/// all steps up to `key` done, the next one running
function stepsDoneThrough(key: StepKey) {
  const s = steps.value, i = s.findIndex((x) => x.key === key);
  if (i < 0) return;
  steps.value = s.map((x, j) => j <= i ? (x.state === "done" ? x : { ...x, state: "done", time: elapsed(), frac: 1 }) : j === i + 1 && x.state === "" ? { ...x, state: "run" } : x);
}
function stepUpdate(key: StepKey, frac: number | undefined, detail: string) {
  const s = steps.value, i = s.findIndex((x) => x.key === key);
  if (i < 0) return;
  // reaching a later step completes the earlier ones
  if (i > 0 && s[i - 1].state !== "done") stepsDoneThrough(s[i - 1].key);
  steps.value = steps.value.map((x, j) => j === i ? { ...x, state: x.state === "done" ? "done" : "run", frac, detail } : x);
}
function stepsEnd(err: string | null) {
  const t = elapsed();
  steps.value = steps.value.map((x) => x.state === "done" ? x : err ? { ...x, state: x.state === "run" ? "fail" : "" } : { ...x, state: "done", time: t, frac: 1 });
  stepNote.value = err === "cancelled" ? "stopped" : "";
}
const mb = (b: number) => b >= 1e6 ? `${(b / 1e6).toFixed(1)} MB` : `${Math.max(1, Math.round(b / 1e3))} kB`;
export { mb };

/// overall progress of the work in hand, 0..1, and the running step's text, for the big bar
export const overall = computed(() => {
  const s = steps.value;
  if (!s.length) return { frac: 0, label: "" };
  let f = 0;
  for (const x of s) f += x.state === "done" ? 1 : x.state === "run" ? (x.frac ?? 0) : 0;
  const cur = s.find((x) => x.state === "run");
  return { frac: f / s.length, label: cur ? `${STEP_NAMES[cur.key]}${cur.detail ? `: ${cur.detail}` : ""}` : "" };
});

// live counters of the threaded build, read from the worker's shared WASM memory
let counters: Uint32Array | null = null, pollId = 0, filesN = 0, filesB = 0;
// a crash with no message, or a WASM trap, is almost always the page's memory running out
const OOM = "the browser ran out of memory: a page gets 4 GB at most, however much the PC has. "
  + "For a model this big use the desktop app (https://github.com/Scydact/revit2print/releases/latest), or keep Simplify to print resolution on, or split at a bigger scale number";
// the core's crash record ([state, length], then the message): 1 panic, 2 out of memory
let crashRec: { head: Uint32Array; buf: ArrayBufferLike; at: number } | null = null;
function crashMessage(): string | null {
  if (!crashRec || Atomics.load(crashRec.head, 0) === 0) return null;
  const state = Atomics.load(crashRec.head, 0), n = Atomics.load(crashRec.head, 1);
  const m = new TextDecoder().decode(new Uint8Array(crashRec.buf, crashRec.at + 8, n).slice());
  return state === 2 ? `${OOM} (${m})` : `the engine stopped with an error: ${m}`;
}
function poll() {
  pollId = 0;
  if (!counters || phase.value === "idle" && !writing.value) return;
  // a pool thread that died leaves the worker waiting forever: end the step here
  const crash = crashMessage();
  if (crash) { current?.finish(crash); return; }
  const [id, done, total] = [Atomics.load(counters, 0), Atomics.load(counters, 1), Atomics.load(counters, 2)];
  const key = BY_ID[id];
  if (key && key !== "files" && steps.value.some((x) => x.key === key && x.state !== "done") && total > 0) {
    const u = UNITS[key];
    stepUpdate(key, Math.min(1, done / total), u ? `${Math.min(done, total).toLocaleString()} / ${total.toLocaleString()} ${u}` : "");
  }
  pollId = requestAnimationFrame(poll);
}
const startPoll = () => { if (counters && !pollId) pollId = requestAnimationFrame(poll); };

// ---- the worker
const q = new URLSearchParams(location.search);
// (the desktop app stops through a command: its flag is only for the page's bookkeeping)
const cancelFlag = isNative ? new Int32Array(1) : self.crossOriginIsolated && typeof SharedArrayBuffer !== "undefined" ? new Int32Array(new SharedArrayBuffer(4)) : null;
let worker: Worker | NativeWorker | null = null;
let queued: (() => void) | null = null;
let current: { kind: "load" | "check" | "run"; onMsg: (d: any) => void; finish: (err?: string) => void } | null = null;

function getWorker() {
  if (worker) return worker;
  worker = isNative ? new NativeWorker() : new Worker(new URL("./worker.ts", import.meta.url), { type: "module" });

  worker.onerror = (e: ErrorEvent) => {
    e.preventDefault();
    const m = e.message || "";
    current?.finish(!m || /unreachable|memory|allocation/i.test(m) ? `${OOM}${m ? ` (${m})` : ""}` : `worker crashed: ${m}`);
  };
  worker.onmessageerror = () => current?.finish("worker sent an unreadable message");
  worker.onmessage = (e: { data: any }) => {
    const d = e.data;
    if (d.ready) {
      workerMode.value = d.ready.mode;
      if (d.ready.progress) {
        const g = d.ready.progress;
        counters = new Uint32Array(g.buf, g.addr, 4);
        crashRec = g.crash ? { head: new Uint32Array(g.buf, g.crash, 2), buf: g.buf, at: g.crash } : null;
      }
      startPoll();
      return;
    }
    try { current?.onMsg(d); } catch (x) { current?.finish(`page error: ${(x as Error).message || x}`); }
  };
  return worker;
}
function killWorker() {
  worker?.terminate();
  worker = null; counters = null; crashRec = null;
}

export const log = (s: string) => { logLines.value = [...logLines.value, s]; };
const nameOf = (s: Src) => (s.file ? s.file.name : (s.path ?? s.url!).split(/[\\/]/).pop() || "model.stl");
const keyOf = (s: Src) => (s.file ? `file:${s.file.name}:${s.file.size}:${s.file.lastModified}` : s.path ? `path:${s.path}` : `url:${s.url}`);
let loadedKey = "", loadedUnits = "", loadedFrom = "";
export const busy = computed(() => phase.value !== "idle");

/// Starts `fn` now, or once the work in progress has stopped (it is asked to stop).
function whenFree(fn: () => void) {
  if (phase.value === "idle" && !writing.value) return fn();
  queued = fn;
  cancel(true);
}

/// Stops the work in progress (between steps or files; the loaded model stays). `keepQueue`:
/// a new request is waiting to start.
export function cancel(keepQueue = false) {
  if (!keepQueue) queued = null;
  if (!current) return;
  if (cancelFlag) { Atomics.store(cancelFlag, 0, 1); if (isNative) nativeCancel(); stepNote.value = "stopping..."; }
  else { const c = current; killWorker(); loadedKey = ""; c.finish("cancelled"); }
}

/// The core's answer when its cached model was simplified for a coarser print than asked
/// for (pipeline::NEEDS_RELOAD): the file is read again and the action run again, once.
const NEEDS_RELOAD = "needs reload: ";
let reloading = false;

function begin(kind: "load" | "check" | "run", keys: StepKey[], msg: Record<string, unknown>, onMsg: (d: any, finish: (err?: string) => void) => void, again?: () => void) {
  if (cancelFlag) Atomics.store(cancelFlag, 0, 0);
  error.value = null;
  phase.value = kind === "load" ? "loading" : kind === "check" ? "checking" : "running";
  stepsStart(keys);
  let ended = false;
  const finish = (err?: string) => {
    if (ended) return;
    ended = true;
    current = null;
    if (kind !== "load") reloading = false;
    batch(() => {
      stepsEnd(err ?? null);
      phase.value = "idle";
      writing.value = false;
      if (err && err !== "cancelled") {
        error.value = err;
        log(`ERROR: ${err}`);
        // a failed run leaves the module in an unknown state: a fresh worker next time
        killWorker(); loadedKey = "";
      } else if (err === "cancelled") log("stopped");
    });
    const next = queued; queued = null;
    if (next) next();
  };
  current = { kind, finish, onMsg: (d) => {
    if (d.log) {
      log(d.log);
      const end = ENDS.find(([, re]) => re.test(d.log));
      if (end) stepsDoneThrough(end[0]);
    }
    if (d.error && again && !reloading && String(d.error).startsWith(NEEDS_RELOAD)) {
      ended = true; current = null; loadedKey = "";
      log(`${String(d.error).slice(NEEDS_RELOAD.length)}: reading the file again`);
      reloading = true;
      phase.value = "idle"; writing.value = false;
      again();
    } else if (d.error) finish(d.error);
    else if (d.cancelled) finish("cancelled");
    else onMsg(d, finish);
  } };
  getWorker().postMessage({ ...msg, forceSt: q.has("st"), cancel: cancelFlag });
  startPoll();
}

// ---- actions

/// A new STL or 3MF: read, weld and prepare it, then show it in 3D. Nothing is cleaned yet.
/// only STL and 3MF can be read; anything else (an image dragged from the page) is turned away
export const SUPPORTED = /\.(stl|3mf)$/i;

export function pickFile(s: Src) {
  const n = nameOf(s);
  if (!SUPPORTED.test(n)) { error.value = `${n} is not an STL or 3MF file.`; return; }
  error.value = null;
  batch(() => {
    src.value = s;
    scaleTouched.value = false;
    form.value = { ...form.value, from: "" };
    checkResult.value = null;
    runResult.value = null;
    info.value = null;
    view.value = {};
    if (previewUrl.value) { URL.revokeObjectURL(previewUrl.value); previewUrl.value = null; }
    logLines.value = [`=== Load: ${nameOf(s)} ===`];
  });
  whenFree(() => load(s));
}

function load(s: Src, then?: () => void) {
  const f = form.value;
  begin("load", ["read", "weld", "prepare"], { cmd: "load", src: s, name: nameOf(s), units: f.units, from: +f.from || 0 }, (d, finish) => {
    if (d.read) {
      const { pass, bytes, total } = d.read;
      stepUpdate(pass === 1 ? "read" : "weld", total ? bytes / total : 0, `${mb(bytes)} / ${mb(total)}`);
      if (pass === 2 && bytes >= total) { stepsDoneThrough("weld"); }
    }
    if (d.loaded) {
      loadedKey = keyOf(s); loadedUnits = f.units; loadedFrom = f.from;
      const i: ModelInfo = d.loaded.info;
      batch(() => {
        info.value = i;
        // a scale model keeps its own scale until the user sets one
        if (i.from_scale && !scaleTouched.value) form.value = { ...form.value, scale: String(i.from_scale) };
        view.value = { raw: { mesh: d.loaded.raw, info: i, name: nameOf(s) } };
        log(`loaded in ${d.loaded.total.toFixed(1)} s (${d.loaded.mode}${d.loaded.memMB ? `, wasm memory ${d.loaded.memMB} MB` : ""}): ${i.triangles.toLocaleString()} triangles, ${i.elements} elements, units ${i.unit} (${i.why})`);
      });
      finish();
      then?.();
    }
  });
}

/// The model must be loaded for the current file and units before a check or run.
function ensureLoaded(next: () => void) {
  const s = src.value;
  if (!s) { error.value = "Choose an STL or 3MF file first."; return; }
  const f = form.value;
  if (loadedKey === keyOf(s) && loadedUnits === f.units && loadedFrom === f.from) return next();
  load(s, next);
}

function rootOf(o: Opts, name: string) {
  const bedName = o.printer ? o.printer.replace(/ 0\.\d+ nozzle$/, "").replace(/[^A-Za-z0-9.-]+/g, "-") : o.bed;
  return `${name.replace(/\.(stl|3mf)$/i, "")}_print_1-${o.scale}_${bedName}`;
}

function showPreview(r: RunResult) {
  if (!r["preview.png"]) return;
  if (previewUrl.value) URL.revokeObjectURL(previewUrl.value);
  previewUrl.value = URL.createObjectURL(new Blob([r["preview.png"] as BlobPart], { type: "image/png" }));
}
function showModel(r: RunResult) {
  if (r.model) view.value = { ...view.value, model: { mesh: r.model, report: r.report } };
  // (sent once per load, when a run first simplified the model)
  if (r.simplified) view.value = { ...view.value, simplified: r.simplified };
}

/// Clean and plan (no pieces): the cleaned model, summary and piece counts.
export function check() {
  whenFree(() => ensureLoaded(() => {
    const s = src.value!, o = toOpts(form.value, true);
    log(`=== Clean: ${nameOf(s)} ===`);
    begin("check", ["analyse", "clean", "plan"], { cmd: "run", name: nameOf(s), root: rootOf(o, nameOf(s)), opts: o }, (d, finish) => {
      if (d.done) {
        const r: RunResult = d.done;
        batch(() => { showPreview(r); showModel(r); checkResult.value = { r, opts: o }; });
        log(`total ${r.total.toFixed(1)} s (${r.mode}${r.memMB ? `, wasm memory ${r.memMB} MB` : ""})`);
        finish();
      }
    }, check);
  }));
}

/// Clean and split: pieces, plates and the print files (written in the background).
export function run() {
  whenFree(() => ensureLoaded(() => {
    const s = src.value!, o = toOpts(form.value, false), root = rootOf(o, nameOf(s));
    log(`=== Clean and split: ${nameOf(s)} ===`);
    const old = runResult.value;
    if (old) old.images.forEach(URL.revokeObjectURL);
    filesN = 0; filesB = 0;
    begin("run", ["analyse", "clean", "plan", "cut", "plates", "files"], { cmd: "run", name: nameOf(s), root, opts: o }, (d, finish) => {
      if (d.stage) {
        // pieces and plates ready: report and 3D view now, files in the background
        const r: RunResult = d.stage;
        batch(() => {
          showPreview(r); showModel(r);
          checkResult.value = { r, opts: { ...o, dry_run: true } };
          runResult.value = { r, opts: o, root, images: [], done: false };
          view.value = { ...view.value, pieces: r };
          stepsDoneThrough("plates");
          stepUpdate("files", 0, "starting");
          phase.value = "idle";
          writing.value = true;
        });
      }
      if (d.file) {
        filesN++; filesB += d.file.bytes;
        stepUpdate("files", undefined, `${filesN}, ${mb(filesB)}: ${d.file.path.split("/").pop()}`);
      }
      if (d.done) {
        const r: RunResult = d.done;
        // the scale actually used (a scale model's own)
        const used = root.replace(/_print_1-[^_]+_/, `_print_${String(r.report.scale).replace(":", "-")}_`);
        const prev = runResult.value;
        // the part and plate STLs came with the stage (for the 3D view), not again here
        const fd = r.fileData || {};
        for (const [k] of r.files || []) if (!fd[k] && prev?.r.meshes?.[k]) fd[k] = prev.r.meshes[k];
        r.fileData = fd;
        const imageNames = ["exploded.png", "assembly.png"].filter((k) => fd[k]);
        const images = imageNames.map((k) => URL.createObjectURL(new Blob([fd[k] as BlobPart], { type: "image/png" })));
        batch(() => {
          runResult.value = { r: { ...r, meshes: prev?.r.meshes, model: undefined }, opts: o, root: used, images, imageNames, done: true };
          steps.value = steps.value.map((x) => x.key === "files" ? { ...x, detail: `${filesN} files, ${mb(filesB)}` } : x);
        });
        log(`total ${r.total.toFixed(1)} s (${r.mode}${r.memMB ? `, wasm memory ${r.memMB} MB` : ""})`);
        finish();
      }
    }, run);
  }));
}

/// Scale only: the whole model at print size as scaled.stl, nothing cleaned or cut (with the
/// preview and report). Fast: no exterior analysis.
export function scaleOnly() {
  whenFree(() => ensureLoaded(() => {
    const s = src.value!, o = toOpts(form.value, false, true), root = rootOf(o, nameOf(s)).replace("_print_", "_scaled_");
    log(`=== Scale only: ${nameOf(s)} ===`);
    const old = runResult.value;
    if (old) old.images.forEach(URL.revokeObjectURL);
    begin("run", ["files"], { cmd: "run", name: nameOf(s), root, opts: o }, (d, finish) => {
      if (d.done) {
        const r: RunResult = d.done;
        // the scale actually used (a scale model's own)
        const used = root.replace(/_scaled_1-[^_]+_/, `_scaled_${String(r.report.scale).replace(":", "-")}_`);
        batch(() => {
          showPreview(r); showModel(r);
          checkResult.value = { r, opts: o };
          runResult.value = { r, opts: o, root: used, images: [], done: true };
          view.value = { ...view.value, pieces: undefined };
          steps.value = steps.value.map((x) => x.key === "files" ? { ...x, detail: `${(r.files || []).length} files` } : x);
        });
        log(`total ${r.total.toFixed(1)} s (${r.mode}${r.memMB ? `, wasm memory ${r.memMB} MB` : ""})`);
        finish();
      }
    }, scaleOnly);
  }));
}

/// Units or the file's scale changed: the model is read again with them on the next check
/// or run; the view of the original model stays.
export function needsReload() {
  const s = src.value;
  return !!s && (loadedKey !== keyOf(s) || loadedUnits !== form.value.units || loadedFrom !== form.value.from);
}

// ---- a rough estimate before any check: the model's box at the chosen scale on the bed
export const estimate = computed(() => {
  const i = info.value, f = form.value;
  const bed = bedSize(f), sc = +f.scale, m = +f.margin;
  if (!i || !bed || !(sc > 0) || !(m >= 0)) return null;
  const size = i.size_m.map((x) => (x * 1000) / sc);
  const bx = bed[0] - 2 * m, by = bed[1] - 2 * m, bz = bed[2];
  if (bx <= 10 || by <= 10) return null;
  // a piece may be as long as the longer bed side when the other side fits the shorter one
  const lng = Math.max(bx, by), sht = Math.min(bx, by);
  const lx = size[1] <= sht ? lng : bx, ly = size[0] <= sht ? lng : by;
  const n = (l: number, b: number) => Math.max(1, Math.ceil(l / b - 1e-9));
  const a = n(size[0], lx) * n(size[1], ly) * n(size[2], bz);
  const r = n(size[1], lx) * n(size[0], ly) * n(size[2], bz);
  return { size, pieces: Math.min(a, f.norot ? a : r) };
});

export const sourceName = computed(() => (src.value ? nameOf(src.value) : null));

// ---- output files of the last run

/// [path, bytes] of every output file of the last finished run, by path.
export const outputs = computed<[string, number][]>(() => {
  const r = runResult.value;
  return r?.done && r.r.files ? [...r.r.files].sort((a, b) => a[0].localeCompare(b[0])) : [];
});

const mime = (p: string) => (p.endsWith(".png") ? "image/png" : p.endsWith(".json") ? "application/json" : p.endsWith(".3mf") ? "model/3mf" : p.endsWith(".zip") ? "application/zip" : "model/stl");

/// An output file's bytes; clean_full.stl (the parts one after another) is made now, not kept.
export function outputBytes(p: string): Uint8Array | undefined {
  const fd = runResult.value?.r.fileData || {};
  return fd[p] || (p === "clean_full.stl" ? joinParts(fd) : undefined);
}

/// clean_full.stl from parts/*.stl in piece order: one header, then every part's triangles
/// (the core writes it the same way).
function joinParts(fd: Record<string, Uint8Array>): Uint8Array {
  const num = (k: string) => +(k.match(/^parts\/P(\d+)_/)?.[1] ?? 0);
  const parts = Object.keys(fd).filter((k) => /^parts\/.*\.stl$/.test(k)).sort((a, b) => num(a) - num(b)).map((k) => fd[k]);
  const n = parts.reduce((a, b) => a + (b.length - 84) / 50, 0);
  const out = new Uint8Array(84 + 50 * n);
  out.set(new TextEncoder().encode("revit2print"));
  new DataView(out.buffer).setUint32(80, n, true);
  let o = 84;
  for (const b of parts) { out.set(b.subarray(84), o); o += b.length - 84; }
  return out;
}

/// Saves output files: one file as itself, several (or `zipName` given) as a ZIP with every
/// path under `prefix`. In the desktop app the app writes them (they never pass the page).
export function saveOutputs(paths: string[], zipName?: string, prefix = "") {
  if (isNative) { saveOutputsNative(paths, zipName, prefix); return; }
  const fd: Record<string, Uint8Array> = {};
  for (const p of paths) { const b = outputBytes(p); if (b) fd[p] = b; }
  if (!zipName && paths.length === 1) { const p = paths[0]; save(new Blob([fd[p] as BlobPart], { type: mime(p) }), p.split("/").pop()!); return; }
  save(zipBlob(paths.map((p) => [prefix ? `${prefix}/${p}` : p, fd[p]])), zipName || "files.zip");
}
