// The 3D view: the original model as loaded (every element, before cleaning), the cleaned
// model at print size (after a check), the pieces exploded (in assembled position, pulled
// apart) or one plate as printed; orbit / pan / zoom, and a section plane across X, Y or Z
// (original, model and exploded views). The camera of each mode, the mode, plate, explode
// amount and section are kept in this browser, so new results or a reload show the same view.
import * as THREE from "three";
import { OrbitControls } from "three/examples/jsm/controls/OrbitControls.js";
import type { RawMesh, ModelInfo, Report, RunResult } from "./types";
import { isDark } from "./theme";
import { sharpEdges } from "./edges";

export type Mode = "original" | "simplified" | "model" | "exploded" | "plates";
/// the section: `pos` 0 (off) to 1 cuts away that share of the model along `n` (from the
/// side `n` points to); n is up by default (floor plans), or the viewing direction
export type Section = { pos: number; n: number[] };
/// view options (the view menu)
export type ViewOpts = { cube: boolean; zoom: boolean; overhangs: boolean; persp: boolean; axes: boolean; grid: boolean; focus: boolean; labels: boolean; com: boolean };
const VIEW_DEFAULTS: ViewOpts = { cube: true, zoom: true, overhangs: false, persp: true, axes: false, grid: false, focus: false, labels: true, com: false };
/// how surfaces are drawn: shaded, shaded with their sharp edges outlined, wireframe (every
/// triangle edge), or x-ray (see-through surfaces with their edges, to see inside)
export type Style = "shaded" | "edges" | "wireframe" | "xray";
type State = { mode: Mode; plate: number; explode: number; cams: Partial<Record<string, { p: number[]; t: number[] }>>; model: string; section: Section; style: Style; shadows: boolean; v: ViewOpts };

// same palette as the exploded.png image (core/src/render.rs PIECE_COLOURS)
const COLOURS = [[230, 90, 70], [70, 140, 220], [90, 180, 90], [220, 170, 50], [160, 100, 200],
  [60, 190, 190], [240, 130, 170], [130, 110, 80], [120, 160, 40], [90, 90, 170]];
const KEY = "revit2print-view";
const MAX_LABELS = 200;
const finite = (a: unknown): a is number[] => Array.isArray(a) && a.length === 3 && a.every(Number.isFinite);

// binary STL -> flat-shaded geometry
function stl(bytes: Uint8Array) {
  const dv = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const n = dv.getUint32(80, true);
  const pos = new Float32Array(n * 9);
  for (let i = 0; i < n; i++) {
    const o = 84 + 50 * i + 12;
    for (let k = 0; k < 9; k++) pos[9 * i + k] = dv.getFloat32(o + 4 * k, true);
  }
  const g = new THREE.BufferGeometry();
  g.setAttribute("position", new THREE.BufferAttribute(pos, 3));
  g.computeVertexNormals();
  g.computeBoundingBox();
  return g;
}
function indexed(m: RawMesh) {
  const g = new THREE.BufferGeometry();
  g.setAttribute("position", new THREE.BufferAttribute(m.pos, 3));
  g.setIndex(new THREE.BufferAttribute(m.idx, 1));
  g.computeBoundingBox();
  return g;
}
function clear(group: THREE.Object3D) {
  group.traverse((o) => {
    const m = o as THREE.Mesh;
    m.geometry?.dispose();
    for (const x of ([] as THREE.Material[]).concat((m.material as THREE.Material) || [])) x.dispose();
  });
  group.clear();
}

/// red over faces facing down more than 45 degrees, above the mesh's own bottom (normals from
/// screen-space derivatives, so any mesh works); clipped by the section like the rest
function overhangMaterial(minZ: number, clip: THREE.Plane) {
  return new THREE.ShaderMaterial({
    uniforms: { uMinZ: { value: minZ } },
    clipping: true, clippingPlanes: [clip],
    transparent: true, depthWrite: false, polygonOffset: true, polygonOffsetFactor: -1, polygonOffsetUnits: -1,
    vertexShader: `#include <clipping_planes_pars_vertex>
      varying vec3 vW; varying float vZ;
      void main() { vec4 mvPosition = modelViewMatrix * vec4(position, 1.0); vW = (modelMatrix * vec4(position, 1.0)).xyz; vZ = position.z;
        gl_Position = projectionMatrix * mvPosition;
        #include <clipping_planes_vertex>
      }`,
    fragmentShader: `#include <clipping_planes_pars_fragment>
      uniform float uMinZ; varying vec3 vW; varying float vZ;
      void main() {
        #include <clipping_planes_fragment>
        vec3 n = normalize(cross(dFdx(vW), dFdy(vW)));
        if (n.z > -0.7071 || vZ < uMinZ + 0.3) discard;
        gl_FragColor = vec4(0.9, 0.15, 0.15, 0.55);
      }`,
  });
}

/// an endless grid at height z: lines every 10 mm, darker every 50 mm, drawn in the shader
/// from world positions (crisp at any zoom) and fading out far from the camera
function infiniteGrid(z: number, far: number) {
  const m = new THREE.Mesh(new THREE.PlaneGeometry(1, 1), new THREE.ShaderMaterial({
    transparent: true, depthWrite: false, side: THREE.DoubleSide,
    uniforms: { uColor: { value: new THREE.Color(0x8a8a86) }, uFar: { value: far } },
    vertexShader: `varying vec3 vW;
      void main() { vec4 w = modelMatrix * vec4(position, 1.0); vW = w.xyz; gl_Position = projectionMatrix * viewMatrix * w; }`,
    fragmentShader: `uniform vec3 uColor; uniform float uFar; varying vec3 vW;
      float line(float step) { vec2 g = abs(fract(vW.xy / step - 0.5) - 0.5) / fwidth(vW.xy / step); return 1.0 - min(min(g.x, g.y), 1.0); }
      void main() {
        float a = max(line(10.0) * 0.45, line(50.0));
        float fade = 1.0 - smoothstep(0.35, 1.0, distance(vW, cameraPosition) / uFar);
        a *= 0.4 * fade;
        if (a < 0.01) discard;
        gl_FragColor = vec4(uColor, a);
      }`,
  }));
  m.scale.set(1e5, 1e5, 1);
  m.position.z = z;
  m.renderOrder = -1;
  m.frustumCulled = false;
  return m;
}

/// one camera for the original, cleaned and exploded views (they line up), one for the plates
const camKey = (m: Mode) => (m === "plates" ? "plates" : "scene");

export class Viewer {
  readonly ok: boolean;
  state: State = { mode: "original", plate: 1, explode: 0.6, cams: {}, model: "", section: { pos: 0, n: [0, 0, 1] }, style: "edges", shadows: false, v: { ...VIEW_DEFAULTS } };
  plateNames: string[] = [];
  has = { original: false, simplified: false, model: false, exploded: false, plates: false };
  onChange: () => void = () => {};
  /// after every frame drawn (the view cube follows the camera)
  onCamera: () => void = () => {};
  private host: HTMLElement;
  private renderer!: THREE.WebGLRenderer;
  private labelsEl!: HTMLDivElement;
  private scene = new THREE.Scene();
  private camera = new THREE.PerspectiveCamera(35, 1, 1, 100000);
  /// orthographic view: follows the perspective camera (which the controls drive), sized to
  /// the same distance, so orbit and zoom work the same
  private ortho = new THREE.OrthographicCamera(-1, 1, 1, -1, 1, 100000);
  private helpers = new THREE.Group();
  private selected: THREE.Object3D | null = null;
  private active(): THREE.Camera {
    if (this.state.v.persp) return this.camera;
    const c = this.camera, o = this.ortho;
    const half = c.position.distanceTo(this.controls.target) * Math.tan(THREE.MathUtils.degToRad(c.fov) / 2);
    o.left = -half * c.aspect; o.right = half * c.aspect; o.top = half; o.bottom = -half;
    o.near = -c.far; o.far = c.far;
    o.position.copy(c.position); o.quaternion.copy(c.quaternion);
    o.updateProjectionMatrix(); o.updateMatrixWorld();
    return o;
  }
  private controls!: OrbitControls;
  private clip = new THREE.Plane(new THREE.Vector3(0, 0, -1), 1e9);
  private camSun!: THREE.DirectionalLight;
  private shadowSun = new THREE.DirectionalLight(0xffffff, 1.6);
  private ground = new THREE.Mesh(new THREE.PlaneGeometry(1, 1), new THREE.ShadowMaterial({ opacity: 0.28 }));
  private groups = { original: new THREE.Group(), simplified: new THREE.Group(), model: new THREE.Group(), exploded: new THREE.Group(), plates: new THREE.Group() };
  private pieces: { mesh: THREE.Mesh; offset: THREE.Vector3; centre: THREE.Vector3; label: HTMLSpanElement; plate: number }[] = [];
  /// the right-click menu on a piece (show it in the other view)
  private menuEl!: HTMLDivElement;
  private flashId = 0;
  private plateGroups: THREE.Group[] = [];
  private plateLabels: { el: HTMLSpanElement; at: THREE.Vector3 }[] = [];
  private tipEl!: HTMLDivElement;
  private anim = 0;
  private rawScale = { factor: 1, min: [0, 0, 0] as number[], scale: 100 };
  /// the cleaned model's frame (report model_frame): the original is placed in it, so the
  /// original, cleaned and exploded views line up and share one camera
  private frame0: { turn_deg: number; base_m: number[]; size_m: number[]; rotated_90: boolean } | null = null;
  private saveT = 0;
  private ro: ResizeObserver | null = null;

  constructor(host: HTMLElement) {
    this.host = host;
    try { Object.assign(this.state, JSON.parse(localStorage.getItem(KEY) || "{}")); } catch (_) { /* private mode */ }
    const sec = this.state.section as Partial<Section>;
    this.state.section = Array.isArray(sec?.n) && sec.n.length === 3 && Number.isFinite(sec.pos) ? { pos: sec.pos!, n: sec.n } : { pos: 0, n: [0, 0, 1] };
    this.state.v = { ...VIEW_DEFAULTS, ...(this.state.v || {}) };
    // shaded + edges became the default (2026-12-04): a style saved before then was the old default
    if (!(this.state as { styleV?: number }).styleV || !["shaded", "edges", "wireframe", "xray"].includes(this.state.style)) this.state.style = "edges";
    (this.state as { styleV?: number }).styleV = 1;
    this.state.shadows = !!this.state.shadows;
    let r: THREE.WebGLRenderer | null = null;
    try { r = new THREE.WebGLRenderer({ antialias: true, preserveDrawingBuffer: true }); } catch (e) { console.warn("3D view: no WebGL", e); }
    this.ok = !!r;
    if (!r) return;
    this.renderer = r;
    r.setPixelRatio(window.devicePixelRatio || 1);
    r.localClippingEnabled = true;
    host.appendChild(r.domElement);
    this.labelsEl = document.createElement("div");
    this.labelsEl.className = "v3labels";
    host.appendChild(this.labelsEl);
    const cam = this.camera;
    cam.up.set(0, 0, 1);
    cam.position.set(-600, -800, 600);
    this.scene.add(cam);
    this.scene.add(new THREE.HemisphereLight(0xffffff, 0x8a8a8a, 1.6));
    const sun = new THREE.DirectionalLight(0xffffff, 1.4);
    sun.position.set(0.4, -0.5, 1);
    cam.add(sun);
    this.camSun = sun;
    // shadows: a sun fixed in the scene (high, from the south-east) and a ground that only
    // shows the shadows; placed to fit what is shown (see `lights`)
    r.shadowMap.enabled = true;
    r.shadowMap.type = THREE.PCFSoftShadowMap;
    const ss = this.shadowSun;
    ss.castShadow = true;
    ss.shadow.mapSize.set(4096, 4096);
    ss.shadow.bias = -0.0005;
    ss.shadow.normalBias = 0.02;
    this.scene.add(ss, ss.target);
    this.ground.receiveShadow = true;
    this.scene.add(this.ground);
    this.controls = new OrbitControls(cam, r.domElement);
    this.controls.screenSpacePanning = true;
    this.controls.addEventListener("change", () => { this.render(); clearTimeout(this.saveT); this.saveT = window.setTimeout(() => this.remember(), 300); });
    // pointer: hovering shows a piece's name; a click (not a drag) on a plate focuses it
    this.tipEl = document.createElement("div");
    this.tipEl.className = "v3tip";
    this.tipEl.hidden = true;
    host.appendChild(this.tipEl);
    this.menuEl = document.createElement("div");
    this.menuEl.className = "v3menu";
    this.menuEl.hidden = true;
    host.appendChild(this.menuEl);
    const closeMenu = (e: Event) => { if (!this.menuEl.hidden && !this.menuEl.contains(e.target as Node)) this.menuEl.hidden = true; };
    addEventListener("pointerdown", closeMenu, true);
    addEventListener("keydown", (e: KeyboardEvent) => { if (e.key === "Escape") this.menuEl.hidden = true; });
    let down: [number, number] | null = null, hoverT = 0;
    const el = r.domElement;
    el.addEventListener("wheel", () => { this.menuEl.hidden = true; }, { passive: true });
    el.addEventListener("pointerdown", (e) => { down = [e.clientX, e.clientY]; });
    el.addEventListener("pointerup", (e) => {
      if (!down || Math.hypot(e.clientX - down[0], e.clientY - down[1]) > 4) { down = null; return; }
      down = null;
      const hit = this.pick(e.clientX, e.clientY);
      // a right click (not a pan) on a piece: show it in the other view
      if (e.button === 2) { if (hit?.name) this.openMenu(hit.name, e); return; }
      if (hit?.plate) this.setPlate(hit.plate);
      this.selected = hit && this.shown() === "exploded" ? this.pieces.find((q) => q.label.textContent === hit.name)?.mesh ?? null : null;
      this.fadePlates();
      this.render();
      this.showTip(hit, e);
    });
    el.addEventListener("pointermove", (e) => {
      if (e.buttons) { this.tipEl.hidden = true; return; }
      const now = performance.now();
      if (now - hoverT < 60) return;
      hoverT = now;
      this.showTip(this.pick(e.clientX, e.clientY), e);
    });
    el.addEventListener("pointerleave", () => { this.tipEl.hidden = true; });
    const g = this.groups;
    this.scene.add(g.original, g.simplified, g.model, g.exploded, g.plates, this.helpers);
    // the page's theme (light, dark or the system's)
    const bg = () => { this.scene.background = new THREE.Color(isDark() ? 0x1b1b1b : 0xf4f4f2); this.render(); };
    bg();
    addEventListener("r2p-theme", bg);
    this.ro = new ResizeObserver(() => this.resize());
    this.ro.observe(host);
  }

  /// the menu for a right-clicked piece (short name, as labelled)
  private openMenu(name: string, e: PointerEvent) {
    const m = this.shown(), p = this.pieces.find((q) => q.label.textContent === name);
    if (!p) return;
    this.tipEl.hidden = true;
    const b = document.createElement("button");
    b.textContent = m === "plates" ? "Show in exploded view" : `Show on its plate (${p.plate})`;
    b.onclick = () => { this.menuEl.hidden = true; if (m === "plates") this.showExploded(name); else this.showOnPlate(name); };
    const t = document.createElement("div");
    t.className = "title";
    t.textContent = m === "plates" ? `${name}, plate ${p.plate}` : name;
    this.menuEl.replaceChildren(t, b);
    this.menuEl.hidden = false;
    const r = this.host.getBoundingClientRect();
    const x = Math.min(e.clientX - r.left, r.width - this.menuEl.offsetWidth - 8), y = Math.min(e.clientY - r.top, r.height - this.menuEl.offsetHeight - 8);
    this.menuEl.style.transform = `translate(${x}px, ${y}px)`;
  }

  /// the exploded view, the piece selected (as if clicked) and in the middle, blinking
  showExploded(name: string) {
    const p = this.pieces.find((q) => q.label.textContent === name);
    if (!p || !this.has.exploded) return;
    this.setMode("exploded");
    this.selected = p.mesh;
    this.fadePlates();
    this.slideTo(p.mesh);
    this.flash([p.mesh.material as THREE.Material]);
  }

  /// its plate in focus, in the plates view, the piece blinking on it
  showOnPlate(name: string) {
    const p = this.pieces.find((q) => q.label.textContent === name);
    if (!p || !this.has.plates || !p.plate) return;
    this.setMode("plates");
    this.setPlate(p.plate);
    const mesh = this.plateGroups[p.plate - 1]?.children.find((o) => (o as THREE.Mesh).userData.ranges) as THREE.Mesh | undefined;
    const r = (mesh?.userData.ranges as { name: string; mat: number }[] | undefined)?.find((q) => q.name === name);
    if (mesh && r) this.flash([(mesh.material as THREE.Material[])[r.mat]]);
  }

  /// a few pulses of the accent colour on the given materials, so the piece is found at once
  private flash(mats: THREE.Material[]) {
    const id = ++this.flashId, t0 = performance.now(), acc = new THREE.Color(0x2f6fdb);
    const set = (k: number) => { for (const m of mats) (m as THREE.MeshLambertMaterial).emissive?.copy(acc).multiplyScalar(k); };
    const step = () => {
      const u = (performance.now() - t0) / 1600;
      if (id !== this.flashId || u >= 1) { set(0); this.render(); return; }
      set(0.8 * Math.max(0, Math.sin(u * 3 * Math.PI)));
      this.render();
      requestAnimationFrame(step);
    };
    requestAnimationFrame(step);
  }

  /// a warning shown at once next to its marker (in place of a slow, small native title)
  private popover(text: string, at: HTMLElement) {
    const r = this.host.getBoundingClientRect(), a = at.getBoundingClientRect();
    this.tipEl.textContent = text;
    this.tipEl.classList.add("warn");
    this.tipEl.hidden = false;
    // under the marker, kept inside the view
    const x = Math.max(8, Math.min(a.left - r.left, r.width - 348)), y = a.bottom - r.top + 8;
    this.tipEl.style.transform = `translate(${x}px, ${Math.min(y, r.height - this.tipEl.offsetHeight - 8)}px)`;
  }

  private showTip(hit: { plate?: number; name?: string } | null, e: PointerEvent) {
    if (this.tipEl.classList.contains("warn")) return;
    const t = hit ? [hit.name, hit.plate ? `plate ${hit.plate}` : ""].filter(Boolean).join(", ") : "";
    this.tipEl.hidden = !t;
    if (!t) return;
    this.tipEl.textContent = t;
    const r = this.host.getBoundingClientRect();
    this.tipEl.style.transform = `translate(${e.clientX - r.left + 14}px, ${e.clientY - r.top + 14}px)`;
  }

  dispose() {
    this.ro?.disconnect();
    if (!this.ok) return;
    for (const g of Object.values(this.groups)) clear(g);
    this.controls.dispose();
    this.renderer.dispose();
    this.renderer.domElement.remove();
    this.labelsEl.remove();
  }

  private save() { try { localStorage.setItem(KEY, JSON.stringify(this.state)); } catch (_) { /* private mode */ } }
  private material(c: number[], clipped = true) {
    return new THREE.MeshLambertMaterial({ color: new THREE.Color(c[0] / 255, c[1] / 255, c[2] / 255), side: THREE.DoubleSide, clippingPlanes: clipped ? [this.clip] : [] });
  }
  private flat(color: number) {
    // flat shading from the screen-space derivatives: no normals to compute for an indexed mesh
    return new THREE.MeshStandardMaterial({ color, roughness: 0.9, metalness: 0, flatShading: true, side: THREE.DoubleSide, clippingPlanes: [this.clip] });
  }

  /// The model as loaded (metres), shown at print size for `scale` (1:scale), from its corner.
  setOriginal(m: RawMesh | null, info: ModelInfo | null, name: string, scale: number) {
    if (!this.ok) return;
    clear(this.groups.original);
    this.has.original = !!m && !!info && m.pos.length > 0;
    if (this.has.original) {
      this.groups.original.add(new THREE.Mesh(indexed(m!), this.flat(0xb9c3cf)));
      this.rawScale.min = info!.min_m;
      this.setScale(scale);
      this.keepCamera(`${name}|1:${scale}`);
    }
    this.apply(false);
  }
  /// The model as simplified to print resolution (metres, as loaded): placed as the original,
  /// so the two compare by switching tabs.
  setSimplified(m: RawMesh | null) {
    if (!this.ok) return;
    clear(this.groups.simplified);
    this.has.simplified = !!m && m.pos.length > 0;
    if (this.has.simplified) this.groups.simplified.add(new THREE.Mesh(indexed(m!), this.flat(0xb9c3cf)));
    this.setScale(this.rawScale.scale);
    this.apply(false);
  }
  /// The scale changed: the original model follows at once (it is not cleaned or cut).
  setScale(scale: number) {
    if (!this.ok || !(scale > 0)) return;
    this.rawScale.scale = scale;
    const s = 1000 / scale, m = this.rawScale.min, f = this.frame0;
    // the simplified model is in the same frame as the original
    for (const g of [this.groups.original, this.groups.simplified]) {
      g.matrixAutoUpdate = false;
      if (f) {
        // as the core does: turn about Z, minus base, times s, then (x, y) -> (y, size_x - x)
        const M = new THREE.Matrix4().makeRotationZ(THREE.MathUtils.degToRad(f.turn_deg));
        M.premultiply(new THREE.Matrix4().makeTranslation(-f.base_m[0], -f.base_m[1], -f.base_m[2]));
        M.premultiply(new THREE.Matrix4().makeScale(s, s, s));
        if (f.rotated_90) M.premultiply(new THREE.Matrix4().set(0, 1, 0, 0, -1, 0, 0, f.size_m[0] * s, 0, 0, 1, 0, 0, 0, 0, 1));
        g.matrix.copy(M);
      } else {
        g.matrix.makeScale(s, s, s).setPosition(-m[0] * s, -m[1] * s, -m[2] * s);
      }
      g.matrixWorldNeedsUpdate = true;
    }
    this.render();
  }

  /// The cleaned model of a check or run: { pos, idx } in model mm.
  setModel(m: RawMesh | null, rep: Report | null) {
    if (!this.ok) return;
    clear(this.groups.model);
    this.has.model = !!m && m.pos.length > 0;
    if (this.has.model) {
      this.groups.model.add(new THREE.Mesh(indexed(m!), this.flat(0xc9c4b8)));
      if (rep) this.keepCamera(`${rep.input}|${rep.scale}`);
      this.frame0 = (rep as { model_frame?: Viewer["frame0"] } | null)?.model_frame ?? null;
      this.setScale(this.rawScale.scale);
      // new results are shown: the cleaned model after a check
      if (this.state.mode === "original") this.state.mode = "model";
    }
    this.apply(false);
  }

  /// The pieces and plates of a run (meshes { "parts/P01_....stl": bytes, "plates/plate_01.stl": ... }).
  setPieces(result: RunResult | null) {
    if (!this.ok) return;
    clear(this.groups.exploded); clear(this.groups.plates);
    this.labelsEl.textContent = "";
    this.pieces = []; this.plateGroups = []; this.plateNames = []; this.plateLabels = [];
    this.has.exploded = this.has.plates = false;
    if (result) this.loadPieces(result);
    this.apply(false);
  }
  private loadPieces(result: RunResult) {
    const rep = result.report, meshes = result.meshes || {};
    const parts = rep.parts || [];
    // explode offsets like exploded.png: a gap of 12% of the median piece size per cell,
    // storeys three times further apart in floor mode
    const sizes = parts.map((p) => Math.max(...p.size)).sort((a, b) => a - b);
    const med = sizes.length ? sizes[sizes.length >> 1] : 0;
    const gap = Math.max(0.12 * med, 10), zgap = rep.floors ? 3 * gap : gap;
    parts.forEach((p, i) => {
      const b = meshes[`parts/${p.name}.stl`];
      if (!b) return;
      const g = stl(b);
      const mesh = new THREE.Mesh(g, this.material(COLOURS[i % COLOURS.length]));
      this.groups.exploded.add(mesh);
      const c = new THREE.Vector3(); g.boundingBox!.getCenter(c);
      const label = document.createElement("span");
      label.textContent = p.name.split("_")[0];
      if (parts.length <= MAX_LABELS) this.labelsEl.appendChild(label);
      this.pieces.push({ mesh, offset: new THREE.Vector3(p.cell[0] * gap, p.cell[1] * gap, p.cell[2] * zgap), centre: c, label, plate: p.plate });
    });
    // plates: the plate STL as printed on the usable bed
    const bed = rep.bed_mm || [256, 256, 256], org = rep.bed_origin_mm || [0, 0];
    const np = rep.plates || 0;
    // every plate at once, in rows (as in Bambu Studio): plate k at column (k-1) % cols
    const cols = Math.max(1, Math.ceil(Math.sqrt(np))), gapX = 0.18 * bed[0], gapY = 0.18 * bed[1];
    for (let k = 1; k <= np; k++) {
      const b = meshes[`plates/plate_${String(k).padStart(2, "0")}.stl`];
      const grp = new THREE.Group();
      if (b) {
        // each piece in its own colour, as in the exploded view (report parts[].plate_tris)
        const g = stl(b);
        const mats: THREE.Material[] = [];
        // which triangles are which piece (for its name under the pointer)
        const ranges: { start: number; count: number; name: string; mat: number }[] = [];
        parts.forEach((p, i) => {
          if (p.plate !== k || !p.plate_tris || !p.plate_tris[1]) return;
          ranges.push({ start: p.plate_tris[0], count: p.plate_tris[1], name: p.name.split("_")[0], mat: mats.length });
          g.addGroup(3 * p.plate_tris[0], 3 * p.plate_tris[1], mats.length);
          mats.push(this.material(COLOURS[i % COLOURS.length], false));
        });
        const mesh = new THREE.Mesh(g, mats.length ? mats : this.material(COLOURS[(k - 1) % COLOURS.length], false));
        mesh.userData.ranges = ranges;
        grp.add(mesh);
      }
      // the plate labels (Label pieces on the plate): one layer of text, where the 3MF has it
      const lb = meshes[`plates/plate_${String(k).padStart(2, "0")}_labels.stl`];
      if (lb) grp.add(new THREE.Mesh(stl(lb), this.material(isDark() ? [235, 235, 230] : [40, 40, 40], false)));
      // usable bed outline and a light floor
      const floor = new THREE.Mesh(new THREE.PlaneGeometry(bed[0], bed[1]), new THREE.MeshBasicMaterial({ color: 0x9a9a96, transparent: true, opacity: 0.25, side: THREE.DoubleSide }));
      floor.position.set(org[0] + bed[0] / 2, org[1] + bed[1] / 2, -0.05);
      grp.add(floor);
      const edge = new THREE.LineSegments(new THREE.EdgesGeometry(new THREE.PlaneGeometry(bed[0], bed[1])), new THREE.LineBasicMaterial({ color: 0x555555 }));
      edge.position.copy(floor.position);
      grp.add(edge);
      grp.userData.plate = k;
      grp.position.set(((k - 1) % cols) * (bed[0] + gapX), -Math.floor((k - 1) / cols) * (bed[1] + gapY), 0);
      this.groups.plates.add(grp);
      this.plateGroups.push(grp);
      // the plate's number at its front left corner
      const lab = document.createElement("span");
      lab.className = "platelabel";
      lab.textContent = String(k);
      // a plate with a warning (pieces close to the bed edge): a triangle, the warning on hover
      const ew = rep.edge_warning;
      if (ew?.plates.includes(k)) {
        const w = document.createElement("span");
        w.className = "platewarn";
        w.textContent = "\u26A0";
        // this plate only, and what to do about it in the page
        const e = ew.edge_mm?.[ew.plates.indexOf(k)] ?? ew.min_edge_mm;
        const text = `Plate ${k}: pieces come within ${e.toFixed(1)} mm of the bed edge, so the 3MF files set a brim of at most ${Math.max(0, e - 0.5).toFixed(1)} mm.\n\nIn another slicer keep the brim that narrow, or raise the brim margin to 5 mm (Print tab), which may split more pieces.`;
        w.addEventListener("pointerenter", () => this.popover(text, w));
        w.addEventListener("pointerleave", () => { this.tipEl.hidden = true; this.tipEl.classList.remove("warn"); });
        lab.appendChild(w);
      }
      this.labelsEl.appendChild(lab);
      this.plateLabels.push({ el: lab, at: new THREE.Vector3(org[0] + 4, org[1] - 0.03 * bed[1], 0).add(grp.position) });
      this.plateNames.push(parts.filter((p) => p.plate === k).map((p) => p.name.split("_")[0]).join(" "));
    }
    this.has.exploded = this.pieces.length > 0;
    this.has.plates = np > 0;
    // new results are shown: the pieces after a run
    if (this.has.exploded && (this.state.mode === "original" || this.state.mode === "simplified" || this.state.mode === "model")) this.state.mode = "exploded";
    if (this.state.plate > np) this.state.plate = Math.max(1, np);
    this.keepCamera(`${rep.input}|${rep.scale}`);
  }

  /// same model (file and scale) as last time: cameras kept; another one: each mode framed anew
  private keepCamera(model: string) {
    if (this.state.model !== model) { this.state.model = model; this.state.cams = {}; }
  }

  /// the mode shown: the one chosen, or the nearest one there is something to show for
  shown(): Mode | null {
    const order: Mode[] = ["plates", "exploded", "model", "simplified", "original"];
    if (this.has[this.state.mode]) return this.state.mode;
    const i = order.indexOf(this.state.mode);
    return order.slice(i).concat(order.slice(0, i).reverse()).find((m) => this.has[m]) ?? null;
  }

  setMode(m: Mode) { this.state.mode = m; this.apply(false); }
  setExplode(v: number) { this.state.explode = v; this.apply(false); }
  /// a plate in focus: the camera slides over to it (same angle and zoom), the others fade
  setPlate(k: number) {
    if (k < 1 || k > this.plateGroups.length) return;
    this.state.plate = k;
    this.styleAll();
    this.fadePlates();
    this.lights();
    this.helpersUpdate();
    if (this.shown() === "plates") this.slideTo(this.plateGroups[k - 1]);
    this.save();
    this.render();
    this.onChange();
  }

  /// plates out of focus at 70% (with their own style's look otherwise)
  private fadePlates() {
    this.plateGroups.forEach((g, i) => {
      const focus = i === this.state.plate - 1;
      g.visible = true;
      g.traverse((o) => {
        const m = o as THREE.Mesh;
        if (!m.isMesh) return;
        for (const x of ([] as THREE.Material[]).concat(m.material as THREE.Material)) {
          if ((x as THREE.MeshBasicMaterial).isMeshBasicMaterial) { x.opacity = focus ? 0.25 : 0.12; continue; }
          if (this.state.style === "xray") continue;
          x.transparent = !focus;
          // focus mode: the others at 15% (70% without it)
          x.opacity = focus ? 1 : this.state.v.focus ? 0.15 : 0.7;
          x.needsUpdate = true;
        }
      });
    });
    // the exploded view in focus mode: a clicked piece stays, the others at 15%
    const sel = this.selected;
    for (const p of this.pieces) {
      if (this.state.style === "xray") continue;
      const dim = this.state.v.focus && !!sel && p.mesh !== sel;
      for (const x of ([] as THREE.Material[]).concat(p.mesh.material as THREE.Material)) {
        x.transparent = dim;
        x.opacity = dim ? 0.15 : 1;
        x.needsUpdate = true;
      }
    }
  }

  /// moves the camera and its target so the group is in the middle (keeping angle and zoom)
  private slideTo(g: THREE.Object3D) {
    const box = new THREE.Box3().setFromObject(g);
    if (box.isEmpty()) return;
    const to = box.getCenter(new THREE.Vector3());
    const from = this.controls.target.clone(), d = to.clone().sub(from), p0 = this.camera.position.clone();
    const t0 = performance.now(), id = ++this.anim;
    const step = () => {
      if (id !== this.anim) return;
      const u = Math.min(1, (performance.now() - t0) / 300), e = u * (2 - u);
      this.controls.target.copy(from).addScaledVector(d, e);
      this.camera.position.copy(p0).addScaledVector(d, e);
      this.controls.update();
      this.render();
      if (u < 1) requestAnimationFrame(step); else this.remember();
    };
    requestAnimationFrame(step);
  }

  /// what is under the pointer: the plate and the piece's name (plates and exploded views)
  private pick(x: number, y: number): { plate?: number; name?: string } | null {
    const m = this.shown();
    if (m !== "plates" && m !== "exploded") return null;
    const r = this.renderer.domElement.getBoundingClientRect();
    const ray = new THREE.Raycaster();
    ray.setFromCamera(new THREE.Vector2(((x - r.left) / r.width) * 2 - 1, -((y - r.top) / r.height) * 2 + 1), this.active());
    if (m === "exploded") {
      const hit = ray.intersectObjects(this.pieces.map((p) => p.mesh), false)[0];
      const p = hit && this.pieces.find((q) => q.mesh === hit.object);
      return p ? { name: p.label.textContent || "" } : null;
    }
    const hit = ray.intersectObjects(this.plateGroups, true)[0];
    if (!hit) return null;
    let o: THREE.Object3D | null = hit.object;
    while (o && o.userData.plate === undefined) o = o.parent;
    const plate = o?.userData.plate as number | undefined;
    const ranges = hit.object.userData.ranges as { start: number; count: number; name: string }[] | undefined;
    const f = hit.faceIndex ?? -1;
    const name = ranges?.find((q) => f >= q.start && f < q.start + q.count)?.name;
    return { plate, name };
  }
  setSection(s: Partial<Section>) { this.state.section = { ...this.state.section, ...s }; this.section(); this.save(); this.render(); this.onChange(); }
  /// the cut faces the current view: what is nearest the viewer goes first
  sectionToView() {
    const d = this.camera.position.clone().sub(this.controls.target).normalize();
    this.setSection({ n: d.toArray(), pos: this.state.section.pos || 0.5 });
  }

  /// the section plane from the state, over the bounds of what is shown
  private section() {
    const sec = this.state.section;
    // the cut's outline follows every change, also when the cut goes away (another view, off)
    this.cutLinesSoon();
    const off = () => { this.clip.normal.set(0, 0, -1); this.clip.constant = 1e9; };
    const m = this.shown();
    if (!(sec.pos > 0) || !m || m === "plates") return off();
    const box = new THREE.Box3().setFromObject(this.groups[m]);
    if (box.isEmpty()) return off();
    const n = new THREE.Vector3().fromArray(sec.n).normalize();
    // extent of the box along n, from its corners
    let lo = Infinity, hi = -Infinity;
    for (let k = 0; k < 8; k++) {
      const c = new THREE.Vector3(k & 1 ? box.max.x : box.min.x, k & 2 ? box.max.y : box.min.y, k & 4 ? box.max.z : box.min.z);
      const d = c.dot(n); lo = Math.min(lo, d); hi = Math.max(hi, d);
    }
    const v = hi - Math.min(1, sec.pos) * (hi - lo);
    if (!Number.isFinite(v)) return off();
    // keeps n . p <= v
    this.clip.normal.copy(n).negate(); this.clip.constant = v;
    this.cutLinesSoon();
  }

  /// the outline of the cut: where the section plane crosses the meshes shown (worked out at
  /// most once a frame while the slider moves)
  private cutLines: THREE.LineSegments | null = null;
  private cutT = 0;
  private cutLinesSoon() {
    if (this.cutT) return;
    this.cutT = requestAnimationFrame(() => { this.cutT = 0; this.cutLinesNow(); this.render(); });
  }
  private cutLinesNow() {
    if (this.cutLines) { this.cutLines.geometry.dispose(); this.scene.remove(this.cutLines); this.cutLines = null; }
    const m = this.shown();
    if (!m || m === "plates" || !(this.state.section.pos > 0) || this.clip.constant > 1e8 || this.state.style === "wireframe") return;
    const n = this.clip.normal, c = this.clip.constant, out: number[] = [];
    const a = new THREE.Vector3(), b = new THREE.Vector3(), d = new THREE.Vector3();
    this.groups[m].updateMatrixWorld(true);
    this.groups[m].traverse((o) => {
      const mesh = o as THREE.Mesh;
      if (!mesh.isMesh || mesh.userData.helper || !mesh.visible) return;
      const pos = mesh.geometry.getAttribute("position"), idx = mesh.geometry.getIndex(), mw = mesh.matrixWorld;
      // the plane in the mesh's own coordinates (one transform instead of one per vertex)
      const local = this.clip.clone().applyMatrix4(mw.clone().invert());
      const ln = local.normal, lc = local.constant;
      const cnt = idx ? idx.count : pos.count, arr = pos.array as Float32Array, ix = idx ? (idx.array as Uint32Array | Uint16Array) : null;
      const dist = (i: number) => ln.x * arr[3 * i] + ln.y * arr[3 * i + 1] + ln.z * arr[3 * i + 2] + lc;
      const pts: THREE.Vector3[] = [];
      for (let t = 0; t + 2 < cnt; t += 3) {
        const i0 = ix ? ix[t] : t, i1 = ix ? ix[t + 1] : t + 1, i2 = ix ? ix[t + 2] : t + 2;
        const d0 = dist(i0), d1 = dist(i1), d2 = dist(i2);
        if ((d0 > 0 && d1 > 0 && d2 > 0) || (d0 < 0 && d1 < 0 && d2 < 0)) continue;
        pts.length = 0;
        for (const [p, q, dp, dq] of [[i0, i1, d0, d1], [i1, i2, d1, d2], [i2, i0, d2, d0]] as const) {
          if ((dp < 0) !== (dq < 0)) {
            const u = dp / (dp - dq);
            a.fromArray(arr, 3 * p); b.fromArray(arr, 3 * q);
            pts.push(a.clone().lerp(b, u));
          }
        }
        if (pts.length === 2) for (const q of pts) { d.copy(q).applyMatrix4(mw); out.push(d.x, d.y, d.z); }
      }
    });
    if (!out.length) return;
    // a hair towards the kept side, so the lines are not hidden in the cut faces
    const g = new THREE.BufferGeometry();
    g.setAttribute("position", new THREE.Float32BufferAttribute(out, 3));
    const off = n.clone().multiplyScalar(0.05);
    g.translate(off.x, off.y, off.z);
    this.cutLines = new THREE.LineSegments(g, new THREE.LineBasicMaterial({ color: isDark() ? 0xe8e8e8 : 0x111111 }));
    this.scene.add(this.cutLines);
  }

  /// a view option (the view menu)
  setOpt<K extends keyof ViewOpts>(k: K, on: ViewOpts[K]) {
    this.state.v = { ...this.state.v, [k]: on };
    this.styleAll(); this.fadePlates(); this.helpersUpdate(); this.labelsUpdate();
    this.save(); this.render(); this.onChange();
  }

  /// the camera looks from `dir` (world, towards the camera) at the same target and distance
  look(dir: number[]) {
    const t = this.controls.target.clone(), dist = this.camera.position.distanceTo(t);
    // straight down or up: a hair off, so "up" (Z) stays defined for the controls
    const d = new THREE.Vector3().fromArray(dir).normalize();
    if (Math.abs(d.z) > 0.999) d.set(0, -1e-3 * Math.sign(d.z || 1), Math.sign(d.z)).normalize();
    const p0 = this.camera.position.clone().sub(t).normalize(), id = ++this.anim, t0 = performance.now();
    const step = () => {
      if (id !== this.anim) return;
      const u = Math.min(1, (performance.now() - t0) / 350), e = u * (2 - u);
      const q = p0.clone().lerp(d, e).normalize();
      this.camera.position.copy(t).addScaledVector(q, dist);
      this.controls.update();
      this.render();
      this.onChange();
      if (u < 1) requestAnimationFrame(step); else this.remember();
    };
    requestAnimationFrame(step);
  }
  iso() { this.look([1, -1, 0.85]); }

  /// frames the selection (the focused plate, or a clicked piece), else everything shown
  fitSelected() {
    const m = this.shown();
    const g = m === "plates" ? this.plateGroups[this.state.plate - 1] : this.selected ?? (m ? this.groups[m] : null);
    if (g) this.frameObject(g);
  }
  /// the rotation the camera views with (for the view cube)
  viewRotation() { return this.camera.matrixWorldInverse.elements.slice(); }

  /// axes, grid and centre of mass of what is shown
  private helpersUpdate() {
    for (const c of [...this.helpers.children]) { (c as THREE.Mesh).geometry?.dispose(); this.helpers.remove(c); }
    const m = this.shown();
    const g = m === "plates" ? this.plateGroups[this.state.plate - 1] : m ? this.groups[m] : null;
    if (!g) return;
    const box = new THREE.Box3().setFromObject(g);
    if (box.isEmpty()) return;
    const size = box.getSize(new THREE.Vector3()), big = Math.max(size.x, size.y, size.z);
    if (this.state.v.axes) {
      const a = new THREE.AxesHelper(0.35 * big);
      a.position.set(box.min.x, box.min.y, box.min.z);
      this.helpers.add(a);
    }
    if (this.state.v.grid) {
      // an endless grid (10 mm, 50 mm lines darker) under what is shown; on the beds' level in
      // the plates view
      // it fades out a few times the size of what is shown away (all the plates, in that view)
      const all = new THREE.Box3().setFromObject(m === "plates" ? this.groups.plates : g);
      const gr = infiniteGrid(m === "plates" ? 0.02 : box.min.z - 0.05, Math.max(600, 3 * all.getSize(new THREE.Vector3()).length()));
      this.helpers.add(gr);
    }
    if (this.state.v.com) {
      // centre of mass: the volume centroid of the closed meshes (signed tetrahedra)
      let vol = 0; const c = new THREE.Vector3(), a = new THREE.Vector3(), b = new THREE.Vector3(), d = new THREE.Vector3();
      g.updateMatrixWorld(true);
      g.traverse((o) => {
        const mesh = o as THREE.Mesh;
        if (!mesh.isMesh || mesh.userData.helper || (mesh.material as THREE.MeshBasicMaterial).isMeshBasicMaterial) return;
        const pos = mesh.geometry.getAttribute("position"), idx = mesh.geometry.getIndex();
        const n = idx ? idx.count : pos.count;
        for (let i = 0; i < n; i += 3) {
          const ia = idx ? idx.getX(i) : i, ib = idx ? idx.getX(i + 1) : i + 1, ic = idx ? idx.getX(i + 2) : i + 2;
          a.fromBufferAttribute(pos, ia).applyMatrix4(mesh.matrixWorld);
          b.fromBufferAttribute(pos, ib).applyMatrix4(mesh.matrixWorld);
          d.fromBufferAttribute(pos, ic).applyMatrix4(mesh.matrixWorld);
          const v = a.dot(b.clone().cross(d)) / 6;
          vol += v; c.addScaledVector(a.clone().add(b).add(d), v / 4);
        }
      });
      if (Math.abs(vol) > 1e-9) {
        c.divideScalar(vol);
        const dot = new THREE.Mesh(new THREE.SphereGeometry(0.015 * big, 16, 12), new THREE.MeshBasicMaterial({ color: 0xe03030, depthTest: false }));
        dot.position.copy(c); dot.renderOrder = 10;
        const stem = new THREE.Mesh(new THREE.CylinderGeometry(0.003 * big, 0.003 * big, c.z - box.min.z, 8), new THREE.MeshBasicMaterial({ color: 0xe03030, depthTest: false }));
        stem.rotation.x = Math.PI / 2; stem.position.set(c.x, c.y, (c.z + box.min.z) / 2); stem.renderOrder = 10;
        this.helpers.add(dot, stem);
      }
    }
  }

  /// piece and plate labels on or off
  private labelsUpdate() {
    const m = this.shown(), on = this.state.v.labels;
    for (const p of this.pieces) p.label.hidden = !on || m !== "exploded";
    for (const l of this.plateLabels) l.el.hidden = !on || m !== "plates";
  }

  setStyle(style: Style) { this.state.style = style; this.styleAll(); this.save(); this.render(); this.onChange(); }
  setShadows(on: boolean) { this.state.shadows = on; this.styleAll(); this.lights(); this.save(); this.render(); this.onChange(); }

  /// the display style and shadows on every mesh (each material keeps its own colour)
  private styleAll() {
    const st = this.state.style, m0 = this.shown();
    // edge outlines cost time on a big mesh: made only for what is on screen
    const onScreen = m0 === "plates" ? this.plateGroups[this.state.plate - 1] : m0 ? this.groups[m0] : null;
    for (const g of Object.values(this.groups)) {
      const vis = g === onScreen || (m0 === "plates" && g === this.groups.plates);
      g.traverse((o) => {
        const inFocus = m0 !== "plates" || g !== this.groups.plates || o.parent === onScreen;
        const m = o as THREE.Mesh;
        if (!m.isMesh || m.userData.helper) return;
        const mats = ([] as THREE.Material[]).concat(m.material as THREE.Material);
        // the plates' bed floor keeps its own look
        if (mats.some((x) => (x as THREE.MeshBasicMaterial).isMeshBasicMaterial)) return;
        for (const x of mats as (THREE.MeshLambertMaterial | THREE.MeshStandardMaterial)[]) {
          x.wireframe = st === "wireframe";
          x.transparent = st === "xray";
          x.opacity = st === "xray" ? 0.18 : 1;
          x.depthWrite = st !== "xray";
          x.needsUpdate = true;
        }
        m.castShadow = m.receiveShadow = this.state.shadows && st !== "xray" && st !== "wireframe";
        // overhangs: faces steeper than 45 degrees from vertical (not the piece's own bottom)
        let oh = m.userData.overhang as THREE.Mesh | undefined;
        if (this.state.v.overhangs && vis && !oh) {
          m.geometry.computeBoundingBox();
          oh = new THREE.Mesh(m.geometry, overhangMaterial(m.geometry.boundingBox!.min.z, this.clip));
          oh.userData.helper = true;
          m.add(oh);
          m.userData.overhang = oh;
        }
        if (oh) oh.visible = this.state.v.overhangs;
        // outlines of the sharp edges (more than 30 degrees), made once per mesh when needed
        // outlines on what is shown: every plate in the plates view (made once per mesh)
        const want = (vis || (m0 === "plates" && g === this.groups.plates)) && (st === "edges" || st === "xray");
        let e = m.userData.edges as THREE.LineSegments | undefined;
        if (want && !e) {
          e = new THREE.LineSegments(sharpEdges(m.geometry, 30), new THREE.LineBasicMaterial({ color: 0x222222, transparent: true, opacity: 0.55, clippingPlanes: [this.clip] }));
          e.userData.helper = true;
          m.add(e);
          m.userData.edges = e;
        }
        if (e) {
          e.visible = st === "edges" || st === "xray";
          (e.material as THREE.LineBasicMaterial).color.set(st === "xray" ? 0x3060b0 : 0x222222);
        }
      });
    }
  }

  /// the shadow sun and ground around what is shown
  private lights() {
    const on = this.state.shadows && this.state.style !== "xray" && this.state.style !== "wireframe";
    const m = this.shown();
    const g = m === "plates" ? this.plateGroups[this.state.plate - 1] : m ? this.groups[m] : null;
    const box = new THREE.Box3();
    if (g) box.setFromObject(g);
    this.shadowSun.visible = this.ground.visible = on && !box.isEmpty();
    this.camSun.intensity = on ? 0.6 : 1.4;
    if (!this.shadowSun.visible) return;
    const c = box.getCenter(new THREE.Vector3()), size = box.getSize(new THREE.Vector3()), r = size.length() / 2 || 1;
    const ss = this.shadowSun, sc = ss.shadow.camera;
    ss.target.position.copy(c);
    ss.position.copy(c).add(new THREE.Vector3(0.5, -0.7, 1).normalize().multiplyScalar(3 * r));
    sc.left = sc.bottom = -1.6 * r; sc.right = sc.top = 1.6 * r; sc.near = 0.1 * r; sc.far = 6 * r;
    sc.updateProjectionMatrix();
    ss.target.updateMatrixWorld();
    // the ground just under the lowest point, wide enough for the long shadows
    this.ground.scale.set(8 * r, 8 * r, 1);
    this.ground.position.set(c.x, c.y, box.min.z - 0.02 * r);
  }

  /// show the current mode; `fit` frames it, else the camera saved for that mode is used
  apply(fit: boolean) {
    if (!this.ok) return;
    const m = this.shown();
    for (const k of Object.keys(this.groups) as Mode[]) this.groups[k].visible = k === m;
    for (const p of this.pieces) p.mesh.position.copy(p.offset).multiplyScalar(this.state.explode);
    this.labelsEl.style.display = m === "exploded" || m === "plates" ? "block" : "none";
    this.labelsUpdate();
    this.section();
    this.styleAll();
    this.fadePlates();
    this.lights();
    this.helpersUpdate();
    const cam = m ? this.state.cams[camKey(m)] : undefined;
    if (m && (fit || !cam || !finite(cam.p) || !finite(cam.t))) this.frame();
    else if (cam) { this.camera.position.fromArray(cam.p); this.controls.target.fromArray(cam.t); this.controls.update(); }
    this.save();
    this.render();
    this.onChange();
  }

  frame() {
    const m = this.shown();
    if (!m) return;
    const g = m === "plates" ? this.plateGroups[this.state.plate - 1] : this.groups[m];
    if (g) this.frameObject(g, m === "plates");
  }
  private frameObject(g: THREE.Object3D, plate = false) {
    const m = plate ? "plates" : "scene";
    const box = new THREE.Box3();
    if (g) box.setFromObject(g);
    if (box.isEmpty()) return;
    const c = box.getCenter(new THREE.Vector3()), r = box.getSize(new THREE.Vector3()).length() / 2;
    if (!(r > 0) || !Number.isFinite(r)) return;
    const dir = m !== "plates" ? new THREE.Vector3(-1, -1.3, 0.9) : new THREE.Vector3(-0.15, -0.9, 1.1);
    // the bounding sphere fits the narrower field of view, with a little room
    const cam = this.camera;
    const fov = THREE.MathUtils.degToRad(cam.fov) / 2, fit = Math.min(fov, Math.atan(Math.tan(fov) * cam.aspect));
    cam.position.copy(c).addScaledVector(dir.normalize(), (r / Math.sin(fit)) * 1.05);
    cam.near = r / 100; cam.far = r * 100; cam.updateProjectionMatrix();
    this.controls.target.copy(c);
    this.controls.update();
    this.remember();
    this.render();
  }

  private remember() {
    const m = this.shown();
    const p = this.camera.position.toArray(), t = this.controls.target.toArray();
    if (!m || ![...p, ...t].every(Number.isFinite)) return;
    this.state.cams[camKey(m)] = { p, t };
    this.save();
  }

  render() {
    if (!this.ok) return;
    const w = this.host.clientWidth, h = this.host.clientHeight;
    if (!w || !h || !this.shown()) return;
    // a view left broken (camera or section not finite) is reset rather than failing every frame
    const bad = (v: THREE.Vector3) => !Number.isFinite(v.x) || !Number.isFinite(v.y) || !Number.isFinite(v.z);
    if (bad(this.camera.position) || bad(this.controls.target) || bad(this.clip.normal) || !Number.isFinite(this.clip.constant)) {
      this.clip.normal.set(0, 0, -1); this.clip.constant = 1e9;
      this.camera.position.set(-600, -800, 600); this.controls.target.set(0, 0, 0);
      this.frame(); this.section();
    }
    try {
      this.renderer.render(this.scene, this.active());
    } catch (e) {
      console.warn("3D view: render failed, view reset", e);
      this.state.cams = {}; this.state.section.pos = 0; this.save();
      this.clip.normal.set(0, 0, -1); this.clip.constant = 1e9;
      return;
    }
    this.onCamera();
    if (this.shown() === "plates") {
      const v = new THREE.Vector3();
      for (const l of this.plateLabels) {
        v.copy(l.at).project(this.active());
        l.el.style.display = v.z > 1 || v.z < -1 ? "none" : "";
        l.el.style.transform = `translate(${((v.x + 1) / 2) * w}px, ${((1 - v.y) / 2) * h}px) translate(-50%, -50%)`;
      }
      return;
    }
    if (this.shown() !== "exploded") return;
    const v = new THREE.Vector3();
    for (const p of this.pieces) {
      v.copy(p.centre).add(p.mesh.position);
      // a piece the section removes (its centre on the cut side) loses its label
      const cutAway = this.clip.distanceToPoint(v) < 0;
      v.project(this.active());
      p.label.style.display = v.z > 1 || v.z < -1 || cutAway ? "none" : "";
      p.label.style.transform = `translate(${((v.x + 1) / 2) * w}px, ${((1 - v.y) / 2) * h}px) translate(-50%, -50%)`;
    }
  }

  private resize() {
    if (!this.ok) return;
    const w = this.host.clientWidth, h = this.host.clientHeight;
    if (!w || !h) return;
    this.renderer.setSize(w, h, false);
    this.camera.aspect = w / h;
    this.camera.updateProjectionMatrix();
    this.render();
  }

  /// the view as a PNG, labels drawn in
  saveImage(base: string) {
    if (!this.ok) return;
    this.render();
    const src = this.renderer.domElement, c = document.createElement("canvas");
    c.width = src.width; c.height = src.height;
    const x = c.getContext("2d")!, k = src.width / Math.max(this.host.clientWidth, 1);
    x.drawImage(src, 0, 0);
    const m = this.shown();
    if (m === "exploded") {
      x.font = `600 ${Math.round(11 * k)}px system-ui, sans-serif`; x.textAlign = "center"; x.textBaseline = "middle";
      const v = new THREE.Vector3();
      for (const p of this.pieces) {
        v.copy(p.centre).add(p.mesh.position).project(this.active());
        if (v.z > 1 || v.z < -1 || !p.label.isConnected || p.label.style.display === "none") continue;
        const px = ((v.x + 1) / 2) * c.width, py = ((1 - v.y) / 2) * c.height, t = p.label.textContent || "", w = x.measureText(t).width + 8 * k;
        x.fillStyle = "rgba(255,255,255,.85)"; x.fillRect(px - w / 2, py - 8 * k, w, 16 * k);
        x.strokeStyle = "#333"; x.strokeRect(px - w / 2, py - 8 * k, w, 16 * k);
        x.fillStyle = "#111"; x.fillText(t, px, py);
      }
    } else if (m === "plates") {
      x.font = `600 ${Math.round(14 * k)}px system-ui, sans-serif`; x.fillStyle = "#111";
      x.fillText(`Plate ${this.state.plate}: ${this.plateNames[this.state.plate - 1] || ""}`, 12 * k, 22 * k);
    }
    c.toBlob((b) => {
      if (!b) return;
      const a = document.createElement("a");
      a.href = URL.createObjectURL(b);
      a.download = `${base.replace(/\.stl$/i, "")}_${m === "plates" ? "plate_" + String(this.state.plate).padStart(2, "0") : m}.png`;
      a.click();
      setTimeout(() => URL.revokeObjectURL(a.href), 2000);
    }, "image/png");
  }
}
