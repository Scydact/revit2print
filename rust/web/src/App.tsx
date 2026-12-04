// The page: settings on the left; progress, downloads and result tabs on the right. Every
// tab stays mounted (hidden when not shown), so the 3D view keeps its meshes and camera.
import { useEffect } from "preact/hooks";
import { useSignal } from "@preact/signals";
import { Settings } from "./components/Settings";
import { StepPills, Busy } from "./components/Progress";
import { View3D } from "./components/View3D";
import { Summary, Images, Log } from "./components/Results";
import { Files, DownloadAll } from "./components/Files";
import { About } from "./components/About";
import { Guide } from "./components/Guide";
import { useTab } from "./components/tabs";
import { pickFile, busy, workerMode, error } from "./engine";

const TABS = [["view3d", "3D"], ["summary", "Summary"], ["images", "Images"], ["files", "Files"], ["log", "Log"], ["guide", "Guide"], ["about", "About"]] as const;
type Tab = (typeof TABS)[number][0];

export function App() {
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
        <h1>revit2print</h1>
        <span class="sub">Revit STL export to cleaned, scaled, bed-sized print parts.</span>
        <span class="mode" id="mode">{mode}</span>
      </header>
      <div class="app">
        <Settings />
        <section class="main">
          <div class="topbar">
            <StepPills />
            <DownloadAll />
          </div>
          <nav class="tabs rtabs" role="tablist">
            {TABS.map(([k, t]) => <button class={tab === k ? "on" : ""} data-tab={k} onClick={() => setTab(k)}>{t}</button>)}
          </nav>
          <div class="mainwrap">
            <div class="rbody">
              <div style={{ display: tab === "view3d" ? "block" : "none" }}><View3D /></div>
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
