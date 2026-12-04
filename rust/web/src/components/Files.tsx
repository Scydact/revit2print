// The Files tab: the print files of the last run, as one ZIP, a ZIP per kind (plates as 3MF
// or STL, parts, images...) or file by file. ZIPs are packed in the page when asked for.
import { runResult, mb } from "../engine";
import { zipBlob, save } from "../zip";
import { Empty } from "./Empty";
import { opts, sameOutput } from "../settings";

type Group = { key: string; title: string; about: string; match: (p: string) => boolean };
const GROUPS: Group[] = [
  { key: "project", title: "Slicer project", about: "Every plate in one project that opens with the printer's settings in OrcaSlicer or Bambu Studio (split into files of 36 plates when there are more).", match: (p) => /^all_plates_orca_bambu.*\.3mf$/.test(p) },
  { key: "plates_3mf", title: "Plates, 3MF", about: "One 3MF per plate, pieces placed on the bed (any slicer).", match: (p) => /^plates\/.*\.3mf$/.test(p) },
  { key: "plates_stl", title: "Plates, STL", about: "One STL per plate, pieces placed on the bed.", match: (p) => /^plates\/.*\.stl$/.test(p) },
  { key: "parts", title: "Parts", about: "One STL per piece, in its place in the model (for assembly or your own plates).", match: (p) => /^parts\//.test(p) },
  { key: "images", title: "Images", about: "The cleaned model on the bed, the exploded view and the assembly map.", match: (p) => /\.png$/.test(p) },
  { key: "model", title: "Model and report", about: "The cleaned model at print size (clean_full.stl) and report.json (every figure of the run).", match: (p) => p === "clean_full.stl" || p === "report.json" },
];

const all = () => {
  const r = runResult.value;
  return r?.done && r.r.fileData ? Object.entries(r.r.fileData).sort((a, b) => a[0].localeCompare(b[0])) : [];
};
const sizeOf = (fs: [string, Uint8Array][]) => fs.reduce((a, f) => a + f[1].length, 0);
const mime = (p: string) => (p.endsWith(".png") ? "image/png" : p.endsWith(".json") ? "application/json" : p.endsWith(".3mf") ? "model/3mf" : "model/stl");
const saveFile = (p: string, d: Uint8Array) => save(new Blob([d as BlobPart], { type: mime(p) }), p.split("/").pop()!);

/// Everything, under one folder named after the model, scale and printer (as the CLI writes it).
export function saveAll() {
  const r = runResult.value;
  if (!r) return;
  save(zipBlob(all().map(([p, d]) => [`${r.root}/${p}`, d])), `${r.root}.zip`);
}

/// The button in the top bar.
export function DownloadAll() {
  const r = runResult.value;
  if (!r) return null;
  const files = all();
  const stale = r.done && !sameOutput(r.opts, opts.value);
  return (
    <div id="output">
      {r.done ? (
        <>
          <button class="btn" onClick={saveAll} title="Every file below in one ZIP: plates/ (STL + 3MF) to print, all_plates_orca_bambu*.3mf, parts/, clean_full.stl, images, report.json. The Files tab has each kind on its own.">
            Download ZIP ({mb(sizeOf(files))})
          </button>
          {stale && <span class="hint err">Settings changed since these files: run again to update them.</span>}
        </>
      ) : <span class="hint">Writing the print files (3MF, images) in the background...</span>}
    </div>
  );
}

export function Files() {
  const r = runResult.value;
  if (!r) return <Empty lines={[["split", "puts the print files here:"], [null, "all in one ZIP, each kind as its own ZIP, or one by one."]]} />;
  if (!r.done) return <p class="empty">Writing the print files in the background...</p>;
  const files = all();
  return (
    <div class="filestab">
      <div class="frow head">
        <div><b>Everything</b><small>{files.length} files, {mb(sizeOf(files))}{r.r.filesTime ? `, written in ${r.r.filesTime.toFixed(1)} s` : ""}: every file below, in a folder named {r.root}</small></div>
        <button class="pri" onClick={saveAll}>Download all (ZIP)</button>
      </div>
      {GROUPS.map((g) => {
        const fs = files.filter(([p]) => g.match(p));
        if (!fs.length) return null;
        return (
          <details class="fgroup">
            <summary class="frow">
              <div><b>{g.title}</b><small>{fs.length} file{fs.length > 1 ? "s" : ""}, {mb(sizeOf(fs))}. {g.about}</small></div>
              {fs.length === 1
                ? <button onClick={(e) => { e.preventDefault(); saveFile(fs[0][0], fs[0][1]); }}>Download</button>
                : <button onClick={(e) => { e.preventDefault(); save(zipBlob(fs), `${r.root}_${g.key}.zip`); }}>Download ZIP</button>}
            </summary>
            <table><tbody>
              {fs.map(([p, d]) => (
                <tr><td>{p}</td><td class="num">{mb(d.length)}</td><td class="num"><a href="#" onClick={(e) => { e.preventDefault(); saveFile(p, d); }}>download</a></td></tr>
              ))}
            </tbody></table>
          </details>
        );
      })}
    </div>
  );
}
