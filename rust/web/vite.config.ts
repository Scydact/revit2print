// Vite: dev server and production build of the web app. Threads (SharedArrayBuffer) need
// cross-origin isolation: the dev and preview servers send the headers; GitHub Pages cannot,
// so public/coi-serviceworker.js adds them there. public/pkg-st and public/pkg-mt (WASM, from
// ../build_wasm.sh) are served as they are, not bundled.
import { defineConfig, type Plugin } from "vite";
import fs from "node:fs";
import { execSync } from "node:child_process";

// the build, for the About tab: time, commit (and whether it had local changes), tag, and the
// engine version from the Rust core crate
const git = (c: string) => { try { return execSync(`git ${c}`, { stdio: ["ignore", "pipe", "ignore"] }).toString().trim(); } catch { return ""; } };
const BUILD = {
  time: new Date().toISOString(),
  commit: git("rev-parse --short HEAD"),
  dirty: git("status --porcelain").length > 0,
  tag: git("describe --tags --exact-match HEAD"),
  engine: (fs.readFileSync(new URL("../core/Cargo.toml", import.meta.url), "utf8").match(/^version\s*=\s*"([^"]+)"/m) || [])[1] || "",
};
import preact from "@preact/preset-vite";

const coi = {
  "Cross-Origin-Opener-Policy": "same-origin",
  "Cross-Origin-Embedder-Policy": "require-corp",
  "Cross-Origin-Resource-Policy": "same-origin",
};

// automated tests: R2P_REF=MODEL.stl serves that file at /ref.stl (open ?url=/ref.stl)
const ref = (): Plugin => {
  // returns nothing: a function returned from these hooks would run as a later middleware
  const serve = (server: { middlewares: { use: (f: (req: any, res: any, next: () => void) => void) => void } }): void => {
    server.middlewares.use((req, res, next) => {
      const f = process.env.R2P_REF;
      if (!f || req.url?.split("?")[0] !== "/ref.stl" || !fs.existsSync(f)) return next();
      res.setHeader("Content-Type", "application/octet-stream");
      res.setHeader("Content-Length", String(fs.statSync(f).size));
      for (const [k, v] of Object.entries(coi)) res.setHeader(k, v);
      if (req.method === "HEAD") return res.end();
      fs.createReadStream(f).pipe(res);
    });
  };
  return { name: "r2p-ref", configureServer: serve, configurePreviewServer: serve };
};

export default defineConfig({
  base: "./",
  define: { __BUILD__: JSON.stringify(BUILD) },
  plugins: [preact(), ref()],
  server: { headers: coi, port: 8766, strictPort: true, host: "127.0.0.1" },
  preview: { headers: coi, port: 8766, strictPort: true, host: "127.0.0.1" },
  worker: { format: "es" },
  build: { outDir: "dist", target: "es2022", chunkSizeWarningLimit: 1500 },
});
