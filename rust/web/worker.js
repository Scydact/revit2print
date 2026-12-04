// revit2print worker: loads the WASM build (threaded when the page is
// cross-origin isolated), streams the STL twice and runs the pipeline in two phases:
// up to the plates (posted as `stage`: report and 3D meshes), then the files (3MF,
// images, ZIP; posted as `done`). A shared flag set by the page (p.cancel, an Int32Array
// on a SharedArrayBuffer) stops either phase between stages or files: `cancelled` is
// posted and the loaded model stays cached for the next run.

const CHUNK = 16 << 20;
let mod = null, wasm = null, mode = "";

async function load(forceSt) {
  if (mod) return;
  const mt = self.crossOriginIsolated && !forceSt;
  mod = await import(mt ? "./pkg-mt/r2p_wasm.js" : "./pkg-st/r2p_wasm.js");
  wasm = await mod.default();
  if (mt) await mod.initThreadPool(navigator.hardwareConcurrency);
  mode = mt ? `${mod.threads()} threads` : "single thread";
}

async function* chunks(src) {
  if (src.file) {
    for (let o = 0; o < src.file.size; o += CHUNK)
      yield new Uint8Array(await src.file.slice(o, o + CHUNK).arrayBuffer());
  } else {
    const r = (await fetch(src.url)).body.getReader();
    for (;;) {
      const { done, value } = await r.read();
      if (done) break;
      yield value;
    }
  }
}

async function size(src) {
  if (src.file) return src.file.size;
  const h = await fetch(src.url, { method: "HEAD" });
  return +h.headers.get("content-length");
}

const memMB = () => Math.round(wasm.memory.buffer.byteLength / 2 ** 20);

// One cached session: the loaded model and its exterior analysis survive
// between runs on the same file (Check then Run, or a new scale or bed).
let session = null, sessionKey = "", modelKey = "";
const keyOf = (src) => src.file ? `file:${src.file.name}:${src.file.size}:${src.file.lastModified}` : `url:${src.url}`;

self.onmessage = async (ev) => {
  const p = ev.data;
  const t0 = performance.now();
  const say = (s) => self.postMessage({ log: s });
  const cancel = p.cancel ? () => Atomics.load(p.cancel, 0) !== 0 : undefined;
  try {
    await load(p.forceSt);
    const key = keyOf(p.src);
    if (session && sessionKey === key && session.loaded()) {
      say(`WASM ${mode}; model already loaded, reusing it`);
      session.clear_outputs();
    } else {
      if (session) { session.free(); session = null; }
      say(`WASM loaded, ${mode}`);
      const s = new mod.Session(await size(p.src));
      const stop = () => { if (cancel && cancel()) { s.free(); throw new Error("cancelled"); } };
      for await (const b of chunks(p.src)) { stop(); s.feed_bounds(b); }
      s.end_bounds();
      for await (const b of chunks(p.src)) { stop(); s.feed_weld(b); }
      const nv = s.end_weld();
      say(`read in ${((performance.now() - t0) / 1000).toFixed(1)} s, ${nv} welded vertices`);
      session = s; sessionKey = key;
    }
    const s = session;
    // the cleaned model for the 3D preview, only when it can differ from the one last sent
    const { dry_run, exploded, labels, threemf, optimise_plates, lay_down, plate_labels, overhang_deg, slivers, max_pieces, ...geo } = p.opts;
    const mkey = key + JSON.stringify(geo);
    const wantModel = mkey !== modelKey;
    const rep = JSON.parse(s.run(p.name, JSON.stringify(p.opts), say, cancel, wantModel));
    const out = { report: rep, total: (performance.now() - t0) / 1000, mode, memMB: memMB() };
    const transfer = [];
    if (wantModel) {
      const pos = s.model_positions(), idx = s.model_indices();
      if (pos.length) { out.model = { pos, idx }; transfer.push(pos.buffer, idx.buffer); modelKey = mkey; }
    }
    const pv = s.file("preview.png");
    if (pv.length) { out["preview.png"] = pv; transfer.push(pv.buffer); }
    if (p.opts.dry_run) { self.postMessage({ done: out }, transfer); return; }
    // meshes for the 3D view: parts in assembled position, plates as printed
    out.meshes = {};
    for (const [k] of JSON.parse(s.files())) {
      if (/^(parts|plates)\/.*\.stl$/.test(k)) { const b = s.file(k); out.meshes[k] = b; transfer.push(b.buffer); }
    }
    self.postMessage({ stage: out }, transfer);
    // phase 2: the files, reported one by one
    const t1 = performance.now();
    const onFile = (path, bytes) => self.postMessage({ file: { path, bytes, t: (performance.now() - t1) / 1000 } });
    const fin = JSON.parse(s.write_files(say, onFile, cancel));
    const done = { report: fin, total: (performance.now() - t0) / 1000, filesTime: (performance.now() - t1) / 1000, mode, memMB: memMB() };
    const tr = [];
    done.files = JSON.parse(s.files());
    done.zip = s.zip(p.root);
    tr.push(done.zip.buffer);
    for (const k of ["assembly.png", "exploded.png"]) {
      const b = s.file(k);
      if (b.length) { done[k] = b; tr.push(b.buffer); }
    }
    s.clear_outputs();
    self.postMessage({ done }, tr);
  } catch (e) {
    const m = String((e && e.message) || e);
    if (m === "cancelled") { if (session) session.clear_outputs(); self.postMessage({ cancelled: true }); }
    else self.postMessage({ error: m });
  }
};
