// The 3D tab: the Viewer (three.js) and its controls. The engine's `view` signal says what
// there is to show; the viewer keeps the mode, cameras and section in this browser.
import { useEffect, useRef, useState } from "preact/hooks";
import { useSignalEffect } from "@preact/signals";
import { Viewer, type Mode } from "../viewer";
import { view, sourceName } from "../engine";
import { form } from "../settings";
import { Welcome } from "./Welcome";

const MODES: [Mode, string, string][] = [
  ["original", "Original", "The model as exported, every element, before cleaning; it follows the scale setting at once"],
  ["simplified", "Simplified", "The same model as the engine works on it: detail finer than the printer can show merged away (Simplify to print resolution, Clean tab), before cleaning. From the last Clean or Clean and split"],
  ["model", "Cleaned", "The cleaned model at print size, from the last Clean or Clean and split"],
  ["exploded", "Exploded", "The pieces of the last run, pulled apart"],
  ["plates", "Plates", "The plates of the last run, as printed"],
];

export function View3D() {
  const host = useRef<HTMLDivElement>(null);
  const [v, setV] = useState<Viewer | null>(null);
  const [, tick] = useState(0);
  useEffect(() => {
    const viewer = new Viewer(host.current!);
    viewer.onChange = () => tick((n) => n + 1);
    (window as unknown as { r2pViewer: Viewer }).r2pViewer = viewer;   // tests and debugging
    setV(viewer);
    return () => viewer.dispose();
  }, []);
  // new data for the view (each part only when it changed)
  const last = useRef<{ raw?: unknown; simplified?: unknown; model?: unknown; pieces?: unknown }>({});
  useSignalEffect(() => {
    const d = view.value;
    if (!v) return;
    const l = last.current;
    if (d.raw !== l.raw) { v.setOriginal(d.raw?.mesh ?? null, d.raw?.info ?? null, d.raw?.name ?? "", +form.peek().scale); l.raw = d.raw; }
    if (d.simplified !== l.simplified) { v.setSimplified(d.simplified ?? null); l.simplified = d.simplified; }
    if (d.model !== l.model) { v.setModel(d.model?.mesh ?? null, d.model?.report ?? null); l.model = d.model; }
    if (d.pieces !== l.pieces) { v.setPieces(d.pieces ?? null); l.pieces = d.pieces; }
  });
  // the original model follows the scale at once
  useSignalEffect(() => { const s = +form.value.scale; if (v) v.setScale(s); });

  if (v && !v.ok) return (
    <div>
      {!view.value.raw && <Welcome onPick={() => document.getElementById("file")?.click()} />}
      <p class="empty">The 3D view needs WebGL, which this browser has turned off. The cleaned model, exploded view and assembly map are in the Images tab.</p>
    </div>
  );
  const shown = v?.shown() ?? null;
  const sec = v?.state.section;
  const o = v?.state.v;
  return (
    <div class="v3root">
      <div class="v3bar" style={{ display: shown ? "flex" : "none" }}>
        <span class="seg">
          {MODES.map(([m, t, title]) => <button class={shown === m ? "on" : ""} disabled={!v?.has[m]} title={title} onClick={() => v?.setMode(m)}>{t}</button>)}
        </span>
        {shown === "exploded" && <label class="v3ctl">Explode <input type="range" min="0" max="1.5" step="0.05" value={v!.state.explode} onInput={(e) => v!.setExplode(+e.currentTarget.value)} /></label>}
        {shown === "plates" && (
          <span class="v3ctl">
            <button aria-label="Previous plate" onClick={() => v!.setPlate(v!.state.plate - 1)}>&lsaquo;</button>
            <span>{`Plate ${v!.state.plate} of ${v!.plateNames.length}: ${v!.plateNames[v!.state.plate - 1] || ""}`}</span>
            <button aria-label="Next plate" onClick={() => v!.setPlate(v!.state.plate + 1)}>&rsaquo;</button>
          </span>
        )}
        <button title="Save this view as a PNG" onClick={() => v?.saveImage(sourceName.value || "model")}>Save image</button>
      </div>
      <div class="v3wrap" style={{ display: shown ? "block" : "none" }}>
        <div id="v3host" ref={host} />
        {v && shown && shown !== "plates" && sec && (
          <div class="v3sec" title="Cuts the view: 0 is no cut; by default from the top down (floor plans)">
            <span>Section view</span>
            <input type="range" min="0" max="1" step="0.001" value={sec.pos} onInput={(e) => v.setSection({ pos: +e.currentTarget.value })} />
            <input type="number" min="0" max="1" step="0.001" value={sec.pos.toFixed(3)} onInput={(e) => { const x = +e.currentTarget.value; if (Number.isFinite(x)) v.setSection({ pos: Math.max(0, Math.min(1, x)) }); }} />
            <button onClick={() => v.sectionToView()} title="The cut faces the current view: what is nearest you goes first">Set viewing angle</button>
            <button class="iconbtn" title="No cut, from the top again" aria-label="Reset the section" onClick={() => v.setSection({ pos: 0, n: [0, 0, 1] })}>&#x21BA;</button>
          </div>
        )}
        {v && o && <Navigator v={v} />}
      </div>
      {!shown && <Welcome onPick={() => document.getElementById("file")?.click()} />}
    </div>
  );
}

// the cube's faces: [label, outward normal (world), up]
const FACES: [string, number[], number[]][] = [
  ["Top", [0, 0, 1], [0, 1, 0]], ["Bottom", [0, 0, -1], [0, -1, 0]], ["Front", [0, -1, 0], [0, 0, 1]],
  ["Back", [0, 1, 0], [0, 0, 1]], ["Right", [1, 0, 0], [0, 0, 1]], ["Left", [-1, 0, 0], [0, 0, 1]],
];
const cross = (a: number[], b: number[]) => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
const H = 38; // half the cube, px
// the axes drawn from the cube's front-left-bottom corner: [label, direction, colour]
// each runs along a cube edge: [label, direction, colour, the normals of the two faces at that edge]
const AXES: [string, number[], string, number[][]][] = [
  ["X", [1, 0, 0], "#e5484d", [[0, -1, 0], [0, 0, -1]]],
  ["Y", [0, 1, 0], "#3fb950", [[-1, 0, 0], [0, 0, -1]]],
  ["Z", [0, 0, 1], "#3b82f6", [[-1, 0, 0], [0, -1, 0]]],
];

/// convex hull of 2D points, counterclockwise on screen (y down: clockwise in maths terms)
function convexHull(p: number[][]) {
  const q = p.slice().sort((a, b) => a[0] - b[0] || a[1] - b[1]);
  const cr = (o: number[], a: number[], b: number[]) => (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
  const lo: number[][] = [], up: number[][] = [];
  for (const x of q) { while (lo.length >= 2 && cr(lo[lo.length - 2], lo[lo.length - 1], x) <= 0) lo.pop(); lo.push(x); }
  for (const x of q.reverse()) { while (up.length >= 2 && cr(up[up.length - 2], up[up.length - 1], x) <= 0) up.pop(); up.push(x); }
  return lo.slice(0, -1).concat(up.slice(0, -1));
}

/// The view cube (it turns with the camera; a face shows that view), and the isometric, view
/// menu and fit buttons, as in OrcaSlicer.
function Navigator({ v }: { v: Viewer }) {
  const cube = useRef<HTMLDivElement>(null), axes = useRef<SVGSVGElement>(null);
  const [menu, setMenu] = useState(false);
  // the view under the pointer (an edge or corner spans two or three faces: all light up)
  const [hover, setHover] = useState("");
  // the menu shows each option's state: drawn again after every toggle
  const [, redraw] = useState(0);
  useEffect(() => {
    v.onCamera = () => {
      const e = v.viewRotation();
      // world -> screen: the camera's rotation, then y down (CSS)
      const m = [e[0], -e[1], e[2], 0, e[4], -e[5], e[6], 0, e[8], -e[9], e[10], 0, 0, 0, 0, 1];
      if (cube.current) cube.current.style.transform = `matrix3d(${m.join(",")})`;
      // the axes: the corner and each axis end projected the same way (x right, y down)
      const P = (p: number[]) => [56 + m[0] * p[0] + m[4] * p[1] + m[8] * p[2], 56 + m[1] * p[0] + m[5] * p[1] + m[9] * p[2]];
      const c = [-H, -H, -H], o = P(c);
      const svg = axes.current;
      // a face looks at the camera when its normal points towards it (view z > 0)
      const facing = (n: number[]) => m[2] * n[0] + m[6] * n[1] + m[10] * n[2] > 1e-3;
      // the cube's outline on screen: the hull of its eight corners
      const hull = convexHull([0, 1, 2, 3, 4, 5, 6, 7].map((k) => P([k & 1 ? H : -H, k & 2 ? H : -H, k & 4 ? H : -H])));
      const inside = (q: number[]) => hull.every((a, i) => { const b = hull[(i + 1) % hull.length]; return (b[0] - a[0]) * (q[1] - a[1]) - (b[1] - a[1]) * (q[0] - a[0]) >= -0.5; });
      const set = (el: Element, a: number[], b: number[]) => { el.setAttribute("x1", String(a[0])); el.setAttribute("y1", String(a[1])); el.setAttribute("x2", String(b[0])); el.setAttribute("y2", String(b[1])); };
      if (svg) AXES.forEach(([, d, , faces], k) => {
        // the part along the cube's edge shows only when one of its two faces does; the end
        // past the cube and the letter always show
        const mid = P(c.map((x, i) => x + d[i] * 2 * H)), e = P(c.map((x, i) => x + d[i] * (2 * H + 9)));
        const [edge, tail, tx] = [svg.children[3 * k], svg.children[3 * k + 1], svg.children[3 * k + 2]];
        set(edge, o, mid);
        edge.setAttribute("visibility", faces.some(facing) ? "visible" : "hidden");
        set(tail, mid, e);
        // the end past the cube: hidden when its corner is (all three faces there look away)
        // and it lands on the cube's outline on screen
        const corner = !faces.some(facing) && !facing(d);
        const lab = [e[0] + (e[0] - o[0]) * 0.1, e[1] + (e[1] - o[1]) * 0.1];
        const hide = corner && (inside(e) || inside(lab));
        tail.setAttribute("visibility", hide ? "hidden" : "visible");
        tx.setAttribute("visibility", hide ? "hidden" : "visible");
        tx.setAttribute("x", String(e[0] + (e[0] - o[0]) * 0.1)); tx.setAttribute("y", String(e[1] + (e[1] - o[1]) * 0.1 + 3));
      });
    };
    v.render();
    return () => { v.onCamera = () => {}; };
  }, [v]);
  const o = v.state.v, st = v.state.style;
  // the cube (and its axes) mounted again: turn it to the camera now, not at the next move
  useEffect(() => { v.render(); }, [o.cube]);
  const items: [string, boolean, () => void][] = [
    ["3D navigator", o.cube, () => v.setOpt("cube", !o.cube)],
    ["Zoom button", o.zoom, () => v.setOpt("zoom", !o.zoom)],
    ["Overhangs", o.overhangs, () => v.setOpt("overhangs", !o.overhangs)],
    ["Outline", st === "edges", () => v.setStyle(st === "edges" ? "shaded" : "edges")],
    ["Wireframe", st === "wireframe", () => v.setStyle(st === "wireframe" ? "edges" : "wireframe")],
    ["X-ray", st === "xray", () => v.setStyle(st === "xray" ? "edges" : "xray")],
    ["Realistic view", v.state.shadows, () => v.setShadows(!v.state.shadows)],
    ["Perspective", o.persp, () => v.setOpt("persp", !o.persp)],
    ["Axes", o.axes, () => v.setOpt("axes", !o.axes)],
    ["Gridlines", o.grid, () => v.setOpt("grid", !o.grid)],
    ["Focus mode", o.focus, () => v.setOpt("focus", !o.focus)],
    ["Labels", o.labels, () => v.setOpt("labels", !o.labels)],
    ["Center of mass", o.com, () => v.setOpt("com", !o.com)],
  ];
  return (
    <div class="v3nav">
      {o.cube && (
        <div class="cubebox" title="Click a face to look at it">
          <svg class="cubeaxes" ref={axes} viewBox="0 0 112 112" width="112" height="112">
            {AXES.map(([t, , col]) => <><line stroke={col} stroke-width="2" stroke-linecap="round" /><line stroke={col} stroke-width="2" stroke-linecap="round" /><text fill={col} text-anchor="middle">{t}</text></>)}
          </svg>
          <div class="cube" ref={cube}>
            {FACES.map(([t, n, up]) => {
              const r = cross(up, n);
              const mt = [r[0], r[1], r[2], 0, -up[0], -up[1], -up[2], 0, n[0], n[1], n[2], 0, n[0] * H, n[1] * H, n[2] * H, 1];
              // 3 x 3 cells: the middle looks at the face, an edge cell along the diagonal with
              // the next face, a corner cell from that corner
              const cells = [1, 0, -1].flatMap((j) => [-1, 0, 1].map((i) => [i, j]));
              return (
                <div class={`face f-${t.toLowerCase()}`} style={{ transform: `matrix3d(${mt.join(",")})` }}>
                  {cells.map(([i, j]) => {
                    const d = [n[0] + i * r[0] + j * up[0], n[1] + i * r[1] + j * up[1], n[2] + i * r[2] + j * up[2]];
                    const key = d.join(",");
                    return (
                      <div class={`cell${i || j ? "" : " mid"}${hover === key ? " hl" : ""}`} title={i || j ? "" : `${t} view`}
                        onPointerEnter={() => setHover(key)} onPointerLeave={() => setHover((h) => (h === key ? "" : h))} onClick={() => v.look(d)}>
                        {i || j ? "" : t}
                      </div>
                    );
                  })}
                </div>
              );
            })}
          </div>
        </div>
      )}
      <div class="navbtns">
        <button class="iconbtn" title="Isometric view" aria-label="Isometric view" onClick={() => v.iso()}>
          <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round"><path d="M12 3l8 4.5v9L12 21l-8-4.5v-9z" /><path d="M12 12l8-4.5M12 12v9M12 12L4 7.5" /></svg>
        </button>
        <span class="menuwrap">
          <button class="iconbtn" title="View options" aria-label="View options" onClick={() => setMenu(!menu)}>&#9776;</button>
          {menu && (
            <div class="viewmenu" onMouseLeave={() => setMenu(false)}>
              {items.map(([t, on, f], i) => (
                <>
                  {(i === 2 || i === 7 || i === 8 || i === 11) && <hr />}
                  <button class={on ? "on" : ""} onClick={() => { f(); redraw((n) => n + 1); }}><span class="eye">{on ? "\u25C9" : "\u25CB"}</span>{t}</button>
                </>
              ))}
            </div>
          )}
        </span>
        {o.zoom && (
          <button class="iconbtn" title="Fit the camera to the selection (a clicked piece or the plate in focus), else everything" aria-label="Fit" onClick={() => v.fitSelected()}>
            <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><circle cx="10.5" cy="10.5" r="6.5" /><path d="M20 20l-4.6-4.6" /></svg>
          </button>
        )}
      </div>
    </div>
  );
}
