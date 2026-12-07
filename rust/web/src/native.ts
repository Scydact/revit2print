// The desktop app (rust/desktop, Tauri): the same page, with the core running natively.
// `NativeWorker` stands in for worker.ts, speaking the same messages through the app's
// commands, so engine.ts only picks which one to start. The pipeline runs natively (no WASM).
// Files are opened by path from the system's dialog or a drop (no copy of a large model through
// the page); output files stay in the app and are saved from there (`saveOutputsNative`); other
// downloads (`<a download>` clicks) and the file input are redirected to native dialogs.

import type { RawMesh } from "./types";

type Tauri = {
  core: { invoke<T = unknown>(cmd: string, args?: unknown, opts?: { headers?: Record<string, string> }): Promise<T> };
  event: { listen<T = unknown>(name: string, f: (e: { payload: T }) => void): Promise<() => void> };
};
const T = (window as unknown as { __TAURI__?: Tauri }).__TAURI__;
// `?wasm` in the app: the WASM core as in a browser (to compare the two in one window)
export const isNative = !!T && !new URLSearchParams(location.search).has("wasm");
const invoke = <R = unknown>(cmd: string, args?: unknown, opts?: { headers?: Record<string, string> }) => T!.core.invoke<R>(cmd, args, opts);

/// Asks the app to stop the work in progress (between stages, files or STL chunks).
export const nativeCancel = () => { invoke("cancel"); };

/// Runs `cmd`, which stages its result in the app (returns the size), and pulls the result in
/// 4 MB chunks: one large response is slow and freezes the page (see rust/desktop/src/main.rs).
async function pull(cmd: string, args?: unknown): Promise<ArrayBuffer> {
  const n = await invoke<number>(cmd, args);
  const out = new Uint8Array(n);
  const step = 4 << 20;
  for (let o = 0; o < n; o += step) out.set(new Uint8Array(await invoke<ArrayBuffer>("outbox", { offset: o, len: step })), o);
  return out.buffer;
}

/// A mesh from the app (`raw_mesh`, `model_mesh`): [u32 count of floats][f32 xyz...][u32 indices...].
async function mesh(cmd: string): Promise<RawMesh> {
  const buf = await pull(cmd);
  const n = new DataView(buf).getUint32(0, true);
  return { pos: new Float32Array(buf, 4, n), idx: new Uint32Array(buf, 4 + 4 * n) };
}

/// The files `list` ([path, bytes]) from the app, by path.
async function fetchFiles(list: [string, number][]) {
  const out: Record<string, Uint8Array> = {};
  if (!list.length) return out;
  const buf = await pull("files_bin", { paths: list.map(([p]) => p) });
  let o = 0;
  for (const [p, n] of list) { out[p] = new Uint8Array(buf, o, n); o += n; }
  return out;
}

export class NativeWorker {
  onmessage: ((e: { data: any }) => void) | null = null;
  onerror: ((e: ErrorEvent) => void) | null = null;
  onmessageerror: (() => void) | null = null;
  private counters = new Uint32Array(4);
  private stop: (() => void)[] = [];
  private ready: Promise<void>;
  private timer = 0;
  private busy = 0;
  private mode = "";
  // key of the cleaned model last sent to the page (as in worker.ts)
  private modelKey = "";

  constructor() {
    this.ready = this.init();
  }

  private post(data: unknown) { this.onmessage?.({ data }); }

  private async init() {
    this.mode = await invoke<string>("mode");
    const on = async <P>(name: string, f: (p: P) => void) => this.stop.push(await T!.event.listen<P>(name, (e) => f(e.payload)));
    await on<string>("r2p-log", (s) => this.post({ log: s }));
    await on("r2p-read", (r) => this.post({ read: r }));
    await on("r2p-file", (f) => this.post({ file: f }));
    // the step counters, polled while a command runs (the page reads them with Atomics.load)
    this.timer = window.setInterval(async () => {
      if (!this.busy) return;
      const c = await invoke<number[]>("progress");
      this.counters.set([c[0], c[1], c[2], 0]);
    }, 100);
    this.post({ ready: { mode: this.mode, progress: { buf: this.counters.buffer, addr: 0 } } });
  }

  terminate() {
    clearInterval(this.timer);
    this.stop.forEach((f) => f());
    this.onmessage = null;
  }

  postMessage(p: any) {
    this.handle(p);
  }

  private async handle(p: any) {
    const t0 = performance.now();
    const secs = () => (performance.now() - t0) / 1000;
    this.busy++;
    try {
      await this.ready;
      if (p.cmd === "load") {
        if (!p.src.path) throw new Error("open the STL with the Open button or drop it on the window");
        this.modelKey = "";
        this.post({ log: `native core, ${this.mode}` });
        const info = await invoke("load", { path: p.src.path, name: p.name, units: p.units, from: p.from });
        const raw = await mesh("raw_mesh");
        this.post({ loaded: { info, raw, total: secs(), mode: this.mode, memMB: 0 } });
        return;
      }
      const { dry_run, exploded, labels, threemf, optimise_plates, lay_down, plate_labels, piece_labels, merge_flat, overhang_deg, slivers, max_pieces, ...geo } = p.opts;
      const mkey = JSON.stringify(geo);
      const wantModel = mkey !== this.modelKey;
      const report = await invoke("run", { name: p.name, opts: p.opts, wantModel });
      const out: Record<string, unknown> = { report, total: secs(), mode: this.mode, memMB: 0 };
      if (wantModel) {
        const m = await mesh("model_mesh");
        if (m.pos.length) { out.model = m; this.modelKey = mkey; }
      }
      const sm = await mesh("simplified_mesh");
      if (sm.pos.length) out.simplified = sm;
      let list = await invoke<[string, number][]>("files");
      const pv = await fetchFiles(list.filter(([k]) => k === "preview.png"));
      if (pv["preview.png"]) out["preview.png"] = pv["preview.png"];
      if (p.opts.scale_only || dry_run) {
        // scale only (scaled.stl) or clean (cleaned.stl), with preview.png and report.json, all
        // at once (kept in the app)
        await invoke("keep_outputs");
        this.post({ done: { ...out, files: list, fileData: pv } });
        return;
      }
      // meshes for the 3D view: parts and plates, and the view-only plate labels
      const views = await invoke<[string, number][]>("views");
      out.meshes = await fetchFiles([...list.filter(([k]) => /^(parts|plates)\/.*\.stl$/.test(k)), ...views]);
      this.post({ stage: out });
      const t1 = performance.now();
      const fin = await invoke("write_files");
      list = await invoke<[string, number][]>("files");
      // the files stay in the app (saved from there); the page gets only the images it shows
      const fileData = await fetchFiles(list.filter(([k]) => k.endsWith(".png")));
      await invoke("keep_outputs");
      this.post({ done: { report: fin, total: secs(), filesTime: (performance.now() - t1) / 1000, mode: this.mode, memMB: 0, files: list, fileData } });
    } catch (e) {
      const m = String((e as Error)?.message ?? e);
      if (m === "cancelled") { invoke("clear_outputs").catch(() => {}); this.post({ cancelled: true }); }
      else this.post({ error: m });
    } finally {
      this.busy--;
    }
  }
}

/// Saves output files of the last run straight from the app: one file as itself, several as a
/// ZIP named `zipName` with every path under `prefix`.
export async function saveOutputsNative(paths: string[], zipName: string | undefined, prefix: string) {
  try { await invoke("save_outputs", { paths, zipName, prefix }); } catch (e) { alert(`Could not save: ${e}`); }
}

/// Saves `data` as `name` through the system's save dialog.
export async function saveNative(name: string, data: Blob | Uint8Array) {
  const bytes = data instanceof Blob ? new Uint8Array(await data.arrayBuffer()) : data;
  await invoke("save_bytes", bytes, { headers: { "x-name": encodeURIComponent(name) } });
}

/// In the app: `<a download href=blob:...>` clicks save through the dialog, and the STL file
/// input opens the system's dialog (by path). `open(path)` loads a picked or dropped file.
export function installNative(open: (path: string) => void) {
  if (!T || !isNative) return;
  document.documentElement.classList.add("native");
  const aClick = HTMLAnchorElement.prototype.click;
  HTMLAnchorElement.prototype.click = function (this: HTMLAnchorElement) {
    if (this.download && this.href.startsWith("blob:")) {
      const name = this.download;
      fetch(this.href).then((r) => r.blob()).then((b) => saveNative(name, b)).catch((e) => alert(`Could not save ${name}: ${e}`));
      return;
    }
    aClick.call(this);
  };
  const iClick = HTMLInputElement.prototype.click;
  HTMLInputElement.prototype.click = function (this: HTMLInputElement) {
    if (this.type === "file" && this.id === "file") {
      invoke<string | null>("pick_stl").then((p) => { if (p) open(p); });
      return;
    }
    iClick.call(this);
  };
  // a file dropped on the window (the app gets the drop, with paths)
  T.event.listen<{ paths: string[] }>("tauri://drag-drop", (e) => {
    const ps = e.payload.paths || [];
    const p = ps.find((x) => /\.(stl|3mf)$/i.test(x)) ?? ps[0];
    if (p) open(p);
  });
}
