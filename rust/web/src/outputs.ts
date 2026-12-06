// The output files of the last run: the list, their bytes, and saving them.
import { computed } from "@preact/signals";
import { runResult } from "./state";
import { isNative, saveOutputsNative } from "./native";
import { zipBlob, save } from "./zip";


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
