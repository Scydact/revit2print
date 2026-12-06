// Smoke test of the desktop app, run in its page (see src/selftest.rs):
//   R2P_SELFTEST=desktop/selftest.js R2P_SAVE_DIR=/tmp/out R2P_STL=model.stl \
//     [R2P_3MF=model.3mf] [R2P_BIG=large.stl] cargo run -p r2p-desktop
// The model paths arrive as window.__R2P_TEST__; prints PASS/FAIL lines, exits 1 on a failure.
(async () => {
  const T = window.__TAURI__;
  const out = (s) => T.core.invoke("selftest_out", { line: String(s) });
  const exit = (c) => T.core.invoke("selftest_exit", { code: c });
  const P = window.__R2P_TEST__;
  let fails = 0;
  const ok = (c, what) => { if (!c) fails++; return out(`${c ? "PASS" : "FAIL"} ${what}`); };
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  try {
    // the page's own engine module (vite may serve it as /src/engine.ts?t=..., another instance)
    const url = performance.getEntriesByType("resource").map((e) => e.name).find((n) => /\/src\/engine\.ts(\?|$)/.test(n));
    const E = await import(url || "/src/engine.ts");
    await out(`engine ${url}`);
    const idle = async (max = 600e3) => {
      const t = Date.now();
      await sleep(200);
      while ((E.phase.value !== "idle" || E.writing.value) && Date.now() - t < max) await sleep(100);
    };
    const t0 = () => performance.now();
    const secs = (t) => ((performance.now() - t) / 1000).toFixed(2);
    const lastLog = () => E.logLines.value.slice(-3).join(" | ");
    await ok(document.documentElement.classList.contains("native"), "page is in native mode");

    // ---- open by the file input's click (the dialog is replaced by R2P_PICK)
    let t = t0();
    E.pickFile({ path: P.stl });
    await sleep(300);
    E.check();
    await idle();
    await ok(!E.error.value && E.info.value, `load + Clean STL (${secs(t)} s) ${E.error.value || ""}`);
    await ok(E.view.value.raw?.mesh.idx.length > 0, `raw mesh shown (${E.view.value.raw?.mesh.idx.length / 3} tris)`);
    await ok(E.view.value.model?.mesh.idx.length > 0, "cleaned model shown");
    await ok(!!E.checkResult.value, "check result");
    await ok(E.view.value.simplified?.idx.length > 0, `simplified model for the view (${E.view.value.simplified?.idx.length / 3} tris)`);

    // ---- Clean and split
    let files = 0;
    t = t0();
    E.run();
    await idle();
    const r = E.runResult.value;
    await ok(!E.error.value && r?.done, `Clean and split (${secs(t)} s) ${E.error.value || ""}`);
    await ok((r?.r.meshes && Object.keys(r.r.meshes).length) > 0, `pieces in 3D (${r && Object.keys(r.r.meshes || {}).length} meshes)`);
    await ok(E.outputs.value.length > 0, `outputs listed (${E.outputs.value.length})`);
    await ok(r?.images.length > 0, `images (${r?.imageNames})`);
    const steps = E.steps.value.map((s) => `${s.key}:${s.state}${s.detail ? `(${s.detail})` : ""}`).join(" ");
    await ok(E.steps.value.every((s) => s.state === "done"), `steps ${steps}`);

    // ---- plate labels on: view-only label meshes reach the 3D view, not the output files
    const S = await import(performance.getEntriesByType("resource").map((e) => e.name).find((n) => /\/src\/settings\.ts(\?|$)/.test(n)) || "/src/settings.ts");
    const f0 = S.form.value;
    S.form.value = { ...f0, plab: true };
    E.run();
    await idle();
    const lr = E.runResult.value;
    const labels = Object.keys(lr?.r.meshes || {}).filter((k) => /_labels\.stl$/.test(k));
    await ok(!E.error.value && labels.length > 0 && !E.outputs.value.some(([p]) => /_labels\.stl$/.test(p)), `plate labels in the view only (${labels})`);

    // ---- split by floor along the slabs: the option reaches the native core
    S.form.value = { ...f0, floors: "1", fshape: "slabs" };
    E.run();
    await idle();
    const fr = E.runResult.value?.r.report;
    await ok(!E.error.value && E.runResult.value?.opts.floor_shape === "slabs" && fr?.floors?.floor_cuts_mm?.length > 0,
      `split by floor along the slabs (${fr?.floors?.floor_cuts_mm?.length} cuts, ${fr?.parts?.length} pieces) ${E.error.value || ""}`);
    S.form.value = f0;
    E.run();
    await idle();

    // ---- saves (R2P_SAVE_DIR)
    const paths = E.outputs.value.map(([p]) => p);
    const one = paths.find((p) => p.endsWith(".json")) || paths[0];
    await E.saveOutputs([one]);
    await E.saveOutputs(paths, `${r.root}.zip`, r.root);
    await E.saveOutputs(paths.filter((p) => p.startsWith("parts/")), `${r.root}_parts.zip`);
    // a page download (<a download href=blob:>), as Save image and settings export do
    const a = document.createElement("a");
    a.href = URL.createObjectURL(new Blob(["hello"], { type: "text/plain" }));
    a.download = "page_download.txt";
    a.click();
    await sleep(1500);
    await out(`SAVED one=${one}`);

    // ---- Scale only
    t = t0();
    E.scaleOnly();
    await idle();
    const s = E.runResult.value;
    await ok(!E.error.value && s?.done && (s.r.files || []).some(([p]) => p === "scaled.stl"), `Scale only (${secs(t)} s) ${(s?.r.files || []).map(([p]) => p)} ${E.error.value || ""}`);
    await E.saveOutputs(["scaled.stl"]);

    // ---- drop (the app's drag-drop event)
    if (P.mf) {
      t = t0();
      await T.event.emit("tauri://drag-drop", { paths: [P.mf], position: { x: 10, y: 10 } });
      await sleep(500);
      await ok(E.src.value?.path === P.mf, "drop picks the 3MF");
      E.check();
      await idle();
      await ok(!E.error.value && E.view.value.model?.mesh.idx.length > 0, `3MF Clean (${secs(t)} s) ${E.error.value || ""} ${lastLog()}`);
    }
    // a dropped file of another kind is turned away
    await T.event.emit("tauri://drag-drop", { paths: ["/tmp/x.png"], position: { x: 1, y: 1 } });
    await sleep(300);
    await ok(/not an STL/.test(E.error.value || ""), `unsupported drop: ${E.error.value}`);

    // ---- cancel during a split of a big model
    if (P.big) {
      t = t0();
      E.pickFile({ path: P.big });
      await sleep(300);
      E.check();
      await idle();
      await ok(!E.error.value, `big load + Clean (${secs(t)} s) ${E.error.value || ""} ${lastLog()}`);
      t = t0();
      E.run();
      await sleep(P.cancelAfter || 4000);
      E.cancel();
      await idle(120e3);
      const stopped = E.logLines.value.slice(-3).some((l) => l === "stopped");
      await ok(stopped && E.phase.value === "idle", `cancel during split (${secs(t)} s) ${lastLog()}`);
      t = t0();
      E.run();
      await idle();
      await ok(!E.error.value && E.runResult.value?.done, `big split after cancel (${secs(t)} s) ${E.error.value || ""} ${lastLog()}`);
    }
    await out("LOG\n" + E.logLines.value.join("\n"));
  } catch (e) {
    fails++;
    await out(`FAIL exception ${e?.stack || e}`);
  }
  await out(fails ? `${fails} FAILED` : "ALL PASSED");
  await exit(fails ? 1 : 0);
})();
