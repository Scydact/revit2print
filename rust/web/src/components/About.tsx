// The About tab: what the page is, its version (build time, commit, tag) and licences.
import { workerMode } from "../engine";
import { isNative } from "../native";

export const REPO = "https://github.com/Scydact/revit2print";
/// the desktop app's downloads (Windows installer, Linux AppImage), newest release
export const RELEASES = `${REPO}/releases/latest`;

export function About() {
  const b = __BUILD__;
  const when = new Date(b.time);
  const mode = workerMode.value || (self.crossOriginIsolated ? `multithreaded (${navigator.hardwareConcurrency} cores)` : "single thread (page not cross-origin isolated)");
  return (
    <div class="about">
      <h2>revit2print</h2>
      <p>Turns a Revit STL export into cleaned, scaled, bed-sized print parts: only the outside (and the stairs) is kept,
        features too thin to print are dropped, the model is scaled for print, and it is split into the fewest pieces that fit
        your printer, with the cuts crossing the fewest elements, packed onto plates.</p>
      <p>It runs in this browser (Rust compiled to WebAssembly): the model never leaves this computer.
        Free software under the <a href={REPO}>AGPL-3.0</a>.</p>
      {!isNative && <>
        <h3>Desktop app</h3>
        <p>The same tool as an app for Windows and Linux, with the engine running natively: faster, and with no 4 GB memory
          limit (a browser page has at most 4 GB, however much the PC has), so it opens models a page cannot. <a href={RELEASES}>Download
          it from the releases page</a> (Windows: the setup .exe; Linux: the AppImage).</p>
      </>}
      <h3>Version</h3>
      <table class="kv"><tbody>
        <tr><th>Release</th><td>{b.tag || "no tag (a development build)"}</td></tr>
        <tr><th>Commit</th><td>{b.commit ? <a href={`${REPO}/commit/${b.commit}`}>{b.commit}</a> : "unknown"}{b.dirty ? " with local changes" : ""}</td></tr>
        <tr><th>Built</th><td>{when.toLocaleString()} ({b.time})</td></tr>
        <tr><th>Engine</th><td>revit2print core {b.engine}; running {mode}</td></tr>
      </tbody></table>
      <h3>Third-party software</h3>
      <p class="hint">three.js (MIT) for the 3D view, Preact (MIT) for the page, coi-serviceworker (MIT) for threads on hosts
        that cannot send the isolation headers, rayon and wasm-bindgen (MIT / Apache-2.0) in the engine.</p>
    </div>
  );
}
