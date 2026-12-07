// The Files tab: the print files of the last run, as one ZIP, a ZIP per kind (plates as 3MF
// or STL, parts, images...) or file by file. ZIPs are packed in the page when asked for.
import { runResult, mb, outputs, saveOutputs, steps } from "../engine";
import { Empty } from "./Empty";
import { opts, sameOutput } from "../settings";

// line icons for the kinds of files (24 x 24, stroke in the text colour)
const ICONS: Record<string, string[]> = {
  all: ["M4 7l2-3h12l2 3v12a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1z", "M4 7h16", "M12 7v2m0 2v2m0 2v2", "M10.5 16h3v3h-3z"],
  project: ["M4 3h16v18H4z", "M4 7h16", "M12 7v4", "M10 11h4l-1 2h-2z", "M7 18h10", "M9 15h6v3H9z"],
  plates_3mf: ["M3 16l9 4 9-4-9-4z", "M9 13.3V8l3-1.5 3 1.5v5.3", "M9 8l3 1.5 3-1.5", "M12 9.5v5"],
  plates_stl: ["M3 16l9 4 9-4-9-4z", "M8 13.5L12 6l4 7.5", "M8 13.5h8", "M12 6v7.5", "M10 9.7l4 3.8"],
  parts: ["M4 4h7v3a2 2 0 1 0 0 4v2H4z", "M13 4h7v9h-3a2 2 0 1 0-4 0z", "M4 15h9v-2", "M4 15v5h16v-5h-3a2 2 0 1 1-4 0"],
  images: ["M3 5h18v14H3z", "M3 16l5-5 4 4 3-3 6 6", "M15.5 9.5a1.5 1.5 0 1 0 0-.01"],
  model: ["M3 8l5-3 5 3v6l-5 3-5-3z", "M3 8l5 3 5-3", "M8 11v6", "M15 9h6v12h-8v-4", "M16.5 13h3M16.5 16h3"],
};
const Icon = ({ k }: { k: string }) => (
  <svg class="ficon" viewBox="0 0 24 24" width="32" height="32" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
    {(ICONS[k] || []).map((d) => <path d={d} />)}
  </svg>
);

type Group = { key: string; title: string; about: string; match: (p: string) => boolean };
const GROUPS: Group[] = [
  { key: "project", title: "Slicer project", about: "Every plate in one project that opens with the printer's settings in OrcaSlicer or Bambu Studio (split into files of 36 plates when there are more).", match: (p) => /^all_plates_orca_bambu.*\.3mf$/.test(p) },
  { key: "plates_3mf", title: "Plates, 3MF", about: "One 3MF per plate, pieces placed on the bed (any slicer).", match: (p) => /^plates\/.*\.3mf$/.test(p) },
  { key: "plates_stl", title: "Plates, STL", about: "One STL per plate, pieces placed on the bed.", match: (p) => /^plates\/.*\.stl$/.test(p) },
  { key: "parts", title: "Parts", about: "One STL per piece, in its place in the model (for assembly or your own plates).", match: (p) => /^parts\//.test(p) },
  { key: "images", title: "Images", about: "The cleaned model on the bed, the exploded view and the assembly map.", match: (p) => /\.png$/.test(p) },
  { key: "model", title: "Model and report", about: "The model at print size (clean_full.stl, the pieces; cleaned.stl, from Clean; scaled.stl, scale only) and report.json (every figure of the run).", match: (p) => p === "clean_full.stl" || p === "cleaned.stl" || p === "scaled.stl" || p === "report.json" },
];

const all = () => outputs.value;
const sizeOf = (fs: [string, number][]) => fs.reduce((a, f) => a + f[1], 0);
const saveFile = (p: string) => saveOutputs([p]);

/// Everything, under one folder named after the model, scale and printer (as the CLI writes it).
export function saveAll() {
  const r = runResult.value;
  if (!r) return;
  saveOutputs(all().map(([p]) => p), `${r.root}.zip`, r.root);
}

/// While the files are written in the background: a bar, the files so far and the current
/// one (the Files step: its bar follows the 3MF writing, its text the files as they arrive).
function FilesProgress(p: { compact?: boolean }) {
  const s = steps.value.find((x) => x.key === "files");
  const pct = Math.round((s?.frac ?? 0) * 100);
  const text = s?.detail && s.detail !== "starting" ? s.detail : "starting";
  return (
    <div class={p.compact ? "filesprog compact" : "filesprog"}>
      <div class="bar"><i style={{ width: `${pct}%` }} /></div>
      <span class="hint">Writing the print files: {text}</span>
    </div>
  );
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
      ) : <FilesProgress compact />}
    </div>
  );
}

export function Files() {
  const r = runResult.value;
  if (!r) return <Empty lines={[["split", "puts the print files here:"], [null, "all in one ZIP, each kind as its own ZIP, or one by one."]]} />;
  if (!r.done) return <div class="empty"><FilesProgress /></div>;
  const files = all();
  return (
    <div class="filestab">
      <div class="frow head">
        <Icon k="all" />
        <div><b>Everything</b><small>{files.length} files, {mb(sizeOf(files))}{r.r.filesTime ? `, written in ${r.r.filesTime.toFixed(1)} s` : ""}: every file below, in a folder named {r.root}</small></div>
        <button class="pri" onClick={saveAll}>Download all (ZIP)</button>
      </div>
      {GROUPS.map((g) => {
        const fs = files.filter(([p]) => g.match(p));
        if (!fs.length) return null;
        return (
          <details class="fgroup">
            <summary class="frow">
              <Icon k={g.key} />
              <div><b>{g.title}</b><small>{fs.length} file{fs.length > 1 ? "s" : ""}, {mb(sizeOf(fs))}. {g.about}</small></div>
              {fs.length === 1
                ? <button onClick={(e) => { e.preventDefault(); saveFile(fs[0][0]); }}>Download</button>
                : <button onClick={(e) => { e.preventDefault(); saveOutputs(fs.map(([p]) => p), `${r.root}_${g.key}.zip`); }}>Download ZIP</button>}
            </summary>
            <table><tbody>
              {fs.map(([p, n]) => (
                <tr><td>{p}</td><td class="num">{mb(n)}</td><td class="num"><a href="#" onClick={(e) => { e.preventDefault(); saveFile(p); }}>download</a></td></tr>
              ))}
            </tbody></table>
          </details>
        );
      })}
    </div>
  );
}
