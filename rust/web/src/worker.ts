// revit2print worker: loads the WASM build (threaded when the page is cross-origin isolated)
// and runs the pipeline. Messages from the page:
//   {cmd: "load", src, name, units, from}  read the STL (two streaming passes) or the 3MF (whole), weld and
//     prepare it; posts `read` progress, then `loaded` {info, raw: {pos, idx}}
//   {cmd: "run", name, root, opts}  clean and split (only clean when opts.dry_run; only scale, with
//     the files at once in `done`, when opts.scale_only): posts
//     `stage` (report, meshes) once the plates are packed, then `file` per file and `done`
//     (the report and every output file)
// Both take `cancel` (an Int32Array on a SharedArrayBuffer): when the page sets it, the work
// stops between stages, files or STL chunks and `cancelled` is posted; the model stays loaded.
// In the threaded build the page gets the WASM memory once (`ready`) and reads the progress
// counters from it while the worker is busy.

/// <reference lib="webworker" />
import type { Src, RawMesh } from "./types";

type Wasm = {
  default: (o?: unknown) => Promise<{ memory: WebAssembly.Memory }>;
  initThreadPool?: (n: number) => Promise<void>;
  threads: () => number;
  crash_address: () => number;
  Session: new (size: number) => Session;
};
type Session = {
  load_3mf(b: Uint8Array): string;
  feed_bounds(b: Uint8Array): void;
  end_bounds(): number;
  feed_weld(b: Uint8Array): void;
  end_weld(): number;
  prepare(name: string, units: string, from: number, log: (s: string) => void): string;
  raw_positions(max: number): Float32Array;
  raw_indices(): Uint32Array;
  progress_address(): number;
  run(name: string, opts: string, log: (s: string) => void, cancel: (() => boolean) | undefined, wantModel: boolean, onFile?: (p: string, data: Uint8Array) => void): string;
  write_files(log: (s: string) => void, onFile: (p: string, data: Uint8Array) => void, cancel: (() => boolean) | undefined): string;
  model_positions(): Float32Array;
  model_indices(): Uint32Array;
  simplified_positions(): Float32Array;
  simplified_indices(): Uint32Array;
  loaded(): boolean;
  clear_outputs(): void;
  file(p: string): Uint8Array;
  take_file(p: string): Uint8Array;
  files(): string;
  views(): string;
  view(p: string): Uint8Array;
  free(): void;
};

const scope = self as unknown as DedicatedWorkerGlobalScope;
const CHUNK = 16 << 20;
// the original model in the 3D view: at most this many triangles (simplified above it)
const RAW_MAX_TRIS = 2_000_000;
let mod: Wasm | null = null, memory: WebAssembly.Memory | null = null, mode = "";

async function load(forceSt: boolean) {
  if (mod) return;
  const mt = scope.crossOriginIsolated && !forceSt;
  const url = new URL(mt ? "../pkg-mt/r2p_wasm.js" : "../pkg-st/r2p_wasm.js", scope.location.href).href;
  mod = (await import(/* @vite-ignore */ url)) as Wasm;
  const w = await mod.default();
  memory = w.memory;
  if (mt && mod.initThreadPool) await mod.initThreadPool(navigator.hardwareConcurrency);
  mode = mt ? `${mod.threads()} threads` : "single thread";
}

async function* chunks(src: Src): AsyncGenerator<Uint8Array> {
  if (src.file) {
    for (let o = 0; o < src.file.size; o += CHUNK) yield new Uint8Array(await src.file.slice(o, o + CHUNK).arrayBuffer());
  } else {
    const r = (await fetch(src.url!)).body!.getReader();
    for (;;) {
      const { done, value } = await r.read();
      if (done) break;
      yield value;
    }
  }
}

async function size(src: Src) {
  if (src.file) return src.file.size;
  const h = await fetch(src.url!, { method: "HEAD" });
  return +(h.headers.get("content-length") || 0);
}

const memMB = () => (memory ? Math.round(memory.buffer.byteLength / 2 ** 20) : 0);
const post = (m: unknown, t: Transferable[] = []) => scope.postMessage(m, t);
class Cancelled extends Error {}

// one loaded model; its exterior analysis is kept between runs
let session: Session | null = null;
// key of the cleaned model last sent to the page (it is sent again only when it can differ)
let modelKey = "";

scope.onmessage = async (ev: MessageEvent) => {
  const p = ev.data;
  const t0 = performance.now();
  const say = (s: string) => post({ log: s });
  const cancel = p.cancel ? () => Atomics.load(p.cancel as Int32Array, 0) !== 0 : undefined;
  try {
    const first = !mod;
    await load(!!p.forceSt);
    if (first) {
      // threaded build: the memory is a SharedArrayBuffer the page can read while we work
      const shared = memory && typeof SharedArrayBuffer !== "undefined" && memory.buffer instanceof SharedArrayBuffer;
      const probe = new mod!.Session(0);
      const addr = probe.progress_address();
      probe.free();
      // and the crash record: a pool thread that dies leaves this worker waiting for it
      post({ ready: { mode, progress: shared ? { buf: memory!.buffer, addr, crash: mod!.crash_address() } : null } });
    }
    if (p.cmd === "load") {
      if (session) { session.free(); session = null; }
      modelKey = "";
      say(`WASM loaded, ${mode}`);
      const total = await size(p.src);
      const s = new mod!.Session(total);
      try {
        if (/\.3mf$/i.test(p.name)) {
          // a 3MF is a ZIP: read whole, then unpacked and placed in one call
          const parts: Uint8Array[] = [];
          let done = 0;
          for await (const b of chunks(p.src)) {
            if (cancel && cancel()) throw new Cancelled();
            parts.push(b);
            done += b.length;
            post({ read: { pass: 1, bytes: done, total } });
          }
          const all = new Uint8Array(done);
          let at = 0;
          for (const b of parts) { all.set(b, at); at += b.length; }
          parts.length = 0;
          say(s.load_3mf(all));
          post({ read: { pass: 2, bytes: done, total: done } });
        } else for (const pass of [1, 2]) {
          let done = 0;
          for await (const b of chunks(p.src)) {
            if (cancel && cancel()) throw new Cancelled();
            if (pass === 1) s.feed_bounds(b); else s.feed_weld(b);
            done += b.length;
            post({ read: { pass, bytes: done, total } });
          }
          if (pass === 1) {
            const n = s.end_bounds();
            say(`${n} triangles`);
          } else {
            const nv = s.end_weld();
            say(`read in ${((performance.now() - t0) / 1000).toFixed(1)} s, ${nv} welded vertices`);
          }
        }
        const info = JSON.parse(s.prepare(p.name, p.units, p.from, say));
        const pos = s.raw_positions(RAW_MAX_TRIS), idx = s.raw_indices();
        session = s;
        const raw: RawMesh = { pos, idx };
        post({ loaded: { info, raw, total: (performance.now() - t0) / 1000, mode, memMB: memMB() } }, [pos.buffer, idx.buffer]);
      } catch (e) {
        s.free();
        throw e;
      }
      return;
    }
    // run: clean and split (or only clean)
    const s = session;
    if (!s || !s.loaded()) throw new Error("load the STL first");
    s.clear_outputs();
    const { dry_run, exploded, labels, threemf, optimise_plates, lay_down, plate_labels, overhang_deg, slivers, max_pieces, ...geo } = p.opts;
    const mkey = JSON.stringify(geo);
    const wantModel = mkey !== modelKey;
    // the output files, kept here rather than in WASM memory (4 GB at most), in the order made
    const kept = new Map<string, Uint8Array>();
    const keep = (path: string, data: Uint8Array) => { kept.delete(path); kept.set(path, data); };
    const rep = JSON.parse(s.run(p.name, JSON.stringify(p.opts), say, cancel, wantModel, keep));
    const out: Record<string, unknown> = { report: rep, total: (performance.now() - t0) / 1000, mode, memMB: memMB() };
    const transfer: Transferable[] = [];
    if (wantModel) {
      const pos = s.model_positions(), idx = s.model_indices();
      if (pos.length) { out.model = { pos, idx }; transfer.push(pos.buffer, idx.buffer); modelKey = mkey; }
    }
    // the model as simplified to print resolution, when this run did it (once per load)
    const sp = s.simplified_positions(), si = s.simplified_indices();
    if (sp.length) { out.simplified = { pos: sp, idx: si }; transfer.push(sp.buffer, si.buffer); }
    const pv = kept.get("preview.png")?.slice();
    if (pv?.length) { out["preview.png"] = pv; transfer.push(pv.buffer); }
    if (p.opts.dry_run && !p.opts.scale_only) { post({ done: out }, transfer); return; }
    if (p.opts.scale_only) {
      // scale only: scaled.stl, preview.png and report.json, all at once
      for (const [k] of JSON.parse(s.files()) as [string, number][]) keep(k, s.take_file(k));
      const list = [...kept].map(([k, b]) => [k, b.length]);
      const data: Record<string, Uint8Array> = {};
      for (const [k, b] of kept) { if (k === "preview.png") continue; data[k] = b; transfer.push(b.buffer); }
      if (pv) data["preview.png"] = pv;
      Object.assign(out, { files: list, fileData: data });
      s.clear_outputs();
      post({ done: out }, transfer);
      return;
    }
    // meshes for the 3D view: parts in assembled position, plates as printed
    // (moved to the page, not copied: its file list takes them from there; 450 MB each for
    // the parts and the plates of a 9M-triangle model)
    const meshes: Record<string, Uint8Array> = {};
    const sent = new Map<string, number>();
    for (const [k, b] of kept) {
      if (/^(parts|plates)\/.*\.stl$/.test(k)) { meshes[k] = b; transfer.push(b.buffer); sent.set(k, b.length); }
    }
    for (const k of sent.keys()) kept.delete(k);
    // the plate labels, for the view only
    for (const [k] of JSON.parse(s.views()) as [string, number][]) { const b = s.view(k); meshes[k] = b; transfer.push(b.buffer); }
    out.meshes = meshes;
    post({ stage: out }, transfer);
    // the files, reported one by one
    const t1 = performance.now();
    const onFile = (path: string, data: Uint8Array) => {
      keep(path, data);
      post({ file: { path, bytes: data.length, t: (performance.now() - t1) / 1000 } });
    };
    const fin = JSON.parse(s.write_files(say, onFile, cancel));
    const done: Record<string, unknown> = { report: fin, total: (performance.now() - t0) / 1000, filesTime: (performance.now() - t1) / 1000, mode, memMB: memMB() };
    const tr: Transferable[] = [];
    // every output file (the page packs ZIPs of any group of them)
    for (const [k] of JSON.parse(s.files()) as [string, number][]) kept.set(k, s.take_file(k));
    // clean_full.stl is the parts one after another: listed here, joined by the page when saved
    const parts = [...sent].filter(([k]) => k.startsWith("parts/"));
    const full: [string, number][] = parts.length ? [["clean_full.stl", 84 + parts.reduce((a, [, n]) => a + n - 84, 0)]] : [];
    done.files = [...[...sent].filter(([k]) => !kept.has(k)), ...[...kept].map(([k, b]) => [k, b.length] as [string, number]), ...full].sort((a, b) => a[0] < b[0] ? -1 : 1);
    const data: Record<string, Uint8Array> = {};
    for (const [k, b] of kept) { data[k] = b; tr.push(b.buffer); }
    // the part and plate STLs already went with the stage (r.meshes)
    done.fileData = data;
    s.clear_outputs();
    post({ done }, tr);
  } catch (e) {
    const m = e instanceof Cancelled ? "cancelled" : String((e as Error)?.message ?? e);
    if (m === "cancelled") { if (session) session.clear_outputs(); post({ cancelled: true }); }
    // a WASM trap: memory ran out (4 GB at most for a page), or a bug (its panic is in the console)
    else if (e instanceof WebAssembly.RuntimeError) post({ error: `WASM stopped (${m}): most likely the page ran out of memory (4 GB at most, however much the PC has). For a model this big use the desktop app (https://github.com/Scydact/revit2print/releases/latest), or turn off Remove interior geometry` });
    else post({ error: m });
  }
};
