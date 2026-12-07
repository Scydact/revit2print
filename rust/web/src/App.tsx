// The page: settings on the left; progress, downloads and result tabs on the right. Every
// tab stays mounted (hidden when not shown), so the 3D view keeps its meshes and camera.
import { useEffect } from "preact/hooks";
import { useSignal } from "@preact/signals";
import { Settings } from "./components/Settings";
import { Busy } from "./components/Progress";
import { View3D } from "./components/View3D";
import { Summary, Images, Log } from "./components/Results";
import { Files, DownloadAll } from "./components/Files";
import { About } from "./components/About";
import { Guide } from "./components/Guide";
import { useTab } from "./components/tabs";
import { pickFile, busy, workerMode, error, sourceName, src, mb } from "./engine";

const TABS = [["view3d", "3D"], ["summary", "Summary"], ["images", "Images"], ["files", "Files"], ["log", "Log"], ["guide", "Guide"], ["about", "About"]] as const;
type Tab = (typeof TABS)[number][0];

const FolderIcon = () => (
  <svg viewBox="0 0 24 24" width="16" height="16" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
    <path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z" />
  </svg>
);

export function App() {
  const name = sourceName.value, size = src.value?.file?.size;
  const [saved, setTab] = useTab<Tab>("rtabs3", "view3d");
  // a tab that no longer exists (Preview moved into Images) falls back to the 3D view
  const tab: Tab = TABS.some(([k]) => k === saved) ? saved : "view3d";
  const dragging = useSignal(false);
  // a file can be dropped anywhere on the page
  useEffect(() => {
    let depth = 0;
    const has = (e: DragEvent) => [...(e.dataTransfer?.types || [])].includes("Files");
    const enter = (e: DragEvent) => { if (has(e)) { depth++; dragging.value = true; } };
    const leave = (e: DragEvent) => { if (has(e) && --depth <= 0) { depth = 0; dragging.value = false; } };
    const over = (e: DragEvent) => { if (has(e)) e.preventDefault(); };
    const drop = (e: DragEvent) => {
      if (!has(e)) return;
      e.preventDefault(); depth = 0; dragging.value = false;
      const f = e.dataTransfer?.files[0];
      if (f && !busy.value) pickFile({ file: f });
    };
    addEventListener("dragenter", enter); addEventListener("dragleave", leave); addEventListener("dragover", over); addEventListener("drop", drop);
    return () => { removeEventListener("dragenter", enter); removeEventListener("dragleave", leave); removeEventListener("dragover", over); removeEventListener("drop", drop); };
  }, []);
  useEffect(() => { document.body.classList.toggle("dragging", dragging.value); }, [dragging.value]);
  // another part of the page can open a tab (a tip's "More in the Guide")
  useEffect(() => {
    const go = (e: Event) => setTab((e as CustomEvent).detail as Tab);
    addEventListener("r2p-tab", go);
    return () => removeEventListener("r2p-tab", go);
  }, []);
  // an error is worth seeing in the summary
  useEffect(() => { if (error.value && tab !== "log") setTab("summary"); }, [error.value]);
  const mode = workerMode.value || (self.crossOriginIsolated ? `multithreaded (${navigator.hardwareConcurrency} cores)` : "single thread (page not cross-origin isolated)");
  return (
    <>
      <header>
        <h1><img class="logo" src="./icon.png" alt="" width="24" height="24" />revit2print</h1>
        {/* the loaded file, with a button to open another; before that, what the app does */}
        {name
          ? <span class="sub file"><b title={name}>{name}</b>{size ? <small> {mb(size)}</small> : null}
              <button class="iconbtn" title="Open another STL or 3MF" aria-label="Open another STL or 3MF" disabled={busy.value} onClick={() => document.getElementById("file")?.click()}><FolderIcon /></button></span>
          : <span class="sub">Revit STL export to cleaned, scaled, bed-sized print parts.</span>}
        <input type="file" id="file" accept=".stl,.STL,.3mf,.3MF" hidden onChange={(e) => { const x = e.currentTarget.files?.[0]; if (x) pickFile({ file: x }); e.currentTarget.value = ""; }} />
        <span class="mode" id="mode">{mode}</span>
        <DownloadAll />
      </header>
      <div class="app">
        <Settings />
        <section class="main">
          <nav class="tabs rtabs" role="tablist">
            {TABS.map(([k, t]) => <button class={tab === k ? "on" : ""} data-tab={k} onClick={() => setTab(k)}>{t}</button>)}
          </nav>
          <div class="mainwrap">
            <div class="rbody">
              <div class="v3tab" style={{ display: tab === "view3d" ? "flex" : "none" }}><View3D /></div>
              <div style={{ display: tab === "summary" ? "block" : "none" }}><Summary /></div>
              <div style={{ display: tab === "images" ? "block" : "none" }}><Images /></div>
              <div style={{ display: tab === "files" ? "block" : "none" }}><Files /></div>
              <div style={{ display: tab === "log" ? "block" : "none" }}><Log /></div>
              <div style={{ display: tab === "guide" ? "block" : "none" }}><Guide /></div>
              <div style={{ display: tab === "about" ? "block" : "none" }}><About /></div>
            </div>
            <Busy />
          </div>
        </section>
      </div>
    </>
  );
}
