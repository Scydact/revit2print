// revit2print 3D view: the cleaned model at print size (from every live preview), the
// pieces exploded (in assembled position, pulled apart) or one plate as printed, with orbit /
// pan / zoom, and a section plane across X, Y or Z (model and exploded views). The camera,
// mode, plate, explode amount and section are kept in this browser, so a new run (other
// settings) or a reload shows the same view.
import * as THREE from "three";
import { OrbitControls } from "three/addons/controls/OrbitControls.js";

const $ = (id) => document.getElementById(id);
// same palette as the exploded.png image (core/src/render.rs PIECE_COLOURS)
const COLOURS = [[230, 90, 70], [70, 140, 220], [90, 180, 90], [220, 170, 50], [160, 100, 200],
  [60, 190, 190], [240, 130, 170], [130, 110, 80], [120, 160, 40], [90, 90, 170]];
const KEY = "revit2print-view";
const MAX_LABELS = 200;

let state = { mode: "exploded", plate: 1, explode: 0.6, cams: {}, model: "", section: { axis: "", pos: 0.5, flip: false } };
try { Object.assign(state, JSON.parse(localStorage.getItem(KEY) || "{}")); } catch (_) {}
state.section = Object.assign({ axis: "", pos: 0.5, flip: false }, state.section);
const save = () => { try { localStorage.setItem(KEY, JSON.stringify(state)); } catch (_) {} };

const host = $("v3host");
// no WebGL (disabled, or no GPU): say so in the 3D tab; the images tab still has the views
let renderer = null;
try { renderer = new THREE.WebGLRenderer({ antialias: true, preserveDrawingBuffer: true }); } catch (e) { console.warn("3D view: no WebGL", e); }
if (!renderer) {
  $("v3empty").textContent = "The 3D view needs WebGL, which this browser has turned off. The exploded view and assembly map are in the Images tab.";
  window.r2pView = { load() {} };
  throw new Error("3D view: no WebGL");
}
renderer.setPixelRatio(window.devicePixelRatio || 1);
renderer.localClippingEnabled = true;
// the section plane: every material of the model and exploded views clips against it
const clip = new THREE.Plane(new THREE.Vector3(0, 0, -1), 0);
host.appendChild(renderer.domElement);
const labelsEl = document.createElement("div");
labelsEl.className = "v3labels";
host.appendChild(labelsEl);

const scene = new THREE.Scene();
const camera = new THREE.PerspectiveCamera(35, 1, 1, 100000);
camera.up.set(0, 0, 1);
camera.position.set(-600, -800, 600);
scene.add(camera);
scene.add(new THREE.HemisphereLight(0xffffff, 0x8a8a8a, 1.6));
const sun = new THREE.DirectionalLight(0xffffff, 1.4);
sun.position.set(0.4, -0.5, 1);
camera.add(sun);
const controls = new OrbitControls(camera, renderer.domElement);
controls.screenSpacePanning = true;

const groups = { model: new THREE.Group(), exploded: new THREE.Group(), plates: new THREE.Group() };
scene.add(groups.model, groups.exploded, groups.plates);
let pieces = [];   // { mesh, offset (full explode), centre, label }
let plateMeshes = [], plateNames = [], loaded = false, hasModel = false, hasPieces = false;

function background() {
  const dark = matchMedia("(prefers-color-scheme: dark)").matches;
  scene.background = new THREE.Color(dark ? 0x1b1b1b : 0xf4f4f2);
}
background();
matchMedia("(prefers-color-scheme: dark)").addEventListener("change", () => { background(); render(); });

// binary STL -> flat-shaded geometry
function stl(bytes) {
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
const material = (c, clipped = true) => new THREE.MeshLambertMaterial({ color: new THREE.Color(c[0] / 255, c[1] / 255, c[2] / 255), side: THREE.DoubleSide, clippingPlanes: clipped ? [clip] : [] });

// the cleaned model of a live preview: { pos: Float32Array xyz, idx: Uint32Array }, model mm
function loadModel(m, rep) {
  clear(groups.model);
  const g = new THREE.BufferGeometry();
  g.setAttribute("position", new THREE.BufferAttribute(m.pos, 3));
  g.setIndex(new THREE.BufferAttribute(m.idx, 1));
  g.computeBoundingBox();
  // flat shading from the screen-space derivatives: no normals to compute for an indexed mesh
  const mat = new THREE.MeshStandardMaterial({ color: 0xc9c4b8, roughness: 0.9, metalness: 0, flatShading: true, side: THREE.DoubleSide, clippingPlanes: [clip] });
  groups.model.add(new THREE.Mesh(g, mat));
  hasModel = true;
  show(rep, false);
}

function clear(group) {
  group.traverse((m) => {
    m.geometry && m.geometry.dispose();
    for (const x of [].concat(m.material || [])) x.dispose();
  });
  group.clear();
}

// one result of a full run: meshes { "parts/P01_....stl": bytes, "plates/plate_01.stl": ... }
function load(result) {
  const rep = result.report, meshes = result.meshes || {};
  clear(groups.exploded); clear(groups.plates);
  labelsEl.textContent = "";
  pieces = []; plateMeshes = []; plateNames = [];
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
    const mesh = new THREE.Mesh(g, material(COLOURS[i % COLOURS.length]));
    groups.exploded.add(mesh);
    const c = new THREE.Vector3(); g.boundingBox.getCenter(c);
    const label = document.createElement("span");
    label.textContent = p.name.split("_")[0];
    if (parts.length <= MAX_LABELS) labelsEl.appendChild(label);
    pieces.push({ mesh, offset: new THREE.Vector3(p.cell[0] * gap, p.cell[1] * gap, p.cell[2] * zgap), centre: c, label });
  });
  // plates: the plate STL as printed on the usable bed
  const bed = rep.bed_mm || [256, 256, 256], org = rep.bed_origin_mm || [0, 0];
  const np = rep.plates || 0;
  for (let k = 1; k <= np; k++) {
    const b = meshes[`plates/plate_${String(k).padStart(2, "0")}.stl`];
    const grp = new THREE.Group();
    if (b) {
      // each piece in its own colour, as in the exploded view (report parts[].plate_tris)
      const g = stl(b);
      const mats = [];
      parts.forEach((p, i) => {
        if (p.plate !== k || !p.plate_tris || !p.plate_tris[1]) return;
        g.addGroup(3 * p.plate_tris[0], 3 * p.plate_tris[1], mats.length);
        mats.push(material(COLOURS[i % COLOURS.length]));
      });
      mats.forEach((m) => { m.clippingPlanes = []; });
      grp.add(new THREE.Mesh(g, mats.length ? mats : material(COLOURS[(k - 1) % COLOURS.length], false)));
    }
    // usable bed outline and a light floor
    const floor = new THREE.Mesh(new THREE.PlaneGeometry(bed[0], bed[1]), new THREE.MeshBasicMaterial({ color: 0x9a9a96, transparent: true, opacity: 0.25, side: THREE.DoubleSide }));
    floor.position.set(org[0] + bed[0] / 2, org[1] + bed[1] / 2, -0.05);
    grp.add(floor);
    const edge = new THREE.LineSegments(new THREE.EdgesGeometry(new THREE.PlaneGeometry(bed[0], bed[1])), new THREE.LineBasicMaterial({ color: 0x555555 }));
    edge.position.copy(floor.position);
    grp.add(edge);
    grp.visible = false;
    groups.plates.add(grp);
    plateMeshes.push(grp);
    plateNames.push(parts.filter((p) => p.plate === k).map((p) => p.name.split("_")[0]).join(" "));
  }
  hasPieces = parts.length > 0;
  if (state.plate > np) state.plate = Math.max(1, np);
  show(rep, true);
}

function show(rep, withPieces) {
  loaded = true;
  $("v3empty").style.display = "none";
  host.style.display = "block";
  $("v3bar").style.display = "flex";
  // same model (file and scale) as last time: keep the camera; another model: frame it
  const model = `${rep.input}|${rep.scale}`;
  const keep = state.model === model;
  state.model = model;
  if (!withPieces && !keep) { hasPieces = false; clear(groups.exploded); clear(groups.plates); pieces = []; plateMeshes = []; labelsEl.textContent = ""; }
  apply(!keep);
}

// the mode shown: the model until there are pieces
const shown = () => (state.mode === "model" || !hasPieces) && hasModel ? "model" : state.mode;

// the section plane from the state, over the bounds of the group shown
function section() {
  const sec = state.section, ax = { x: 0, y: 1, z: 2 }[sec.axis];
  $("v3secpos").disabled = $("v3secflip").disabled = ax === undefined;
  $("v3secax").value = sec.axis; $("v3secpos").value = sec.pos; $("v3secflip").checked = sec.flip;
  if (ax === undefined) { clip.normal.set(0, 0, -1); clip.constant = 1e9; return; }
  const box = new THREE.Box3().setFromObject(shown() === "model" ? groups.model : groups.exploded);
  if (box.isEmpty()) return;
  const lo = box.min.getComponent(ax), hi = box.max.getComponent(ax), v = lo + (+sec.pos || 0) * (hi - lo);
  if (!Number.isFinite(v)) { clip.normal.set(0, 0, -1); clip.constant = 1e9; return; }
  // keeps the side below the plane (a floor plan for Z), or above it when flipped
  const n = new THREE.Vector3(); n.setComponent(ax, sec.flip ? 1 : -1);
  clip.normal.copy(n); clip.constant = sec.flip ? -v : v;
}

// show the current mode; `fit` frames it, else the camera saved for that mode is used
function apply(fit) {
  const m = shown(), ex = m === "exploded", pl = m === "plates";
  groups.model.visible = m === "model"; groups.exploded.visible = ex; groups.plates.visible = pl;
  plateMeshes.forEach((g, i) => { g.visible = pl && i === state.plate - 1; });
  for (const p of pieces) p.mesh.position.copy(p.offset).multiplyScalar(state.explode);
  labelsEl.style.display = ex ? "block" : "none";
  $("v3mode-md").classList.toggle("on", m === "model"); $("v3mode-ex").classList.toggle("on", ex); $("v3mode-pl").classList.toggle("on", pl);
  $("v3mode-ex").disabled = $("v3mode-pl").disabled = !hasPieces; $("v3mode-md").disabled = !hasModel;
  $("v3ex").style.display = ex ? "" : "none"; $("v3pl").style.display = pl ? "" : "none"; $("v3sec").style.display = pl ? "none" : "";
  section();
  $("explode").value = state.explode;
  $("v3plate").textContent = plateMeshes.length ? `Plate ${state.plate} of ${plateMeshes.length}: ${plateNames[state.plate - 1] || ""}` : "no plates";
  const cam = state.cams[m];
  const ok = (a) => Array.isArray(a) && a.length === 3 && a.every(Number.isFinite);
  if (fit || !cam || !ok(cam.p) || !ok(cam.t)) frame(); else { camera.position.fromArray(cam.p); controls.target.fromArray(cam.t); controls.update(); }
  save();
  render();
}

function frame() {
  const box = new THREE.Box3();
  const m = shown();
  const g = m === "model" ? groups.model : m === "exploded" ? groups.exploded : plateMeshes[state.plate - 1];
  if (g) box.setFromObject(g);
  if (box.isEmpty()) return;
  const c = box.getCenter(new THREE.Vector3()), r = box.getSize(new THREE.Vector3()).length() / 2;
  if (!(r > 0) || !Number.isFinite(r)) return;
  const dir = m !== "plates" ? new THREE.Vector3(-1, -1.3, 0.9) : new THREE.Vector3(-0.15, -0.9, 1.1);
  // the bounding sphere fits the narrower field of view, with a little room
  const fov = THREE.MathUtils.degToRad(camera.fov) / 2, fit = Math.min(fov, Math.atan(Math.tan(fov) * camera.aspect));
  camera.position.copy(c).addScaledVector(dir.normalize(), (r / Math.sin(fit)) * 1.05);
  camera.near = r / 100; camera.far = r * 100; camera.updateProjectionMatrix();
  controls.target.copy(c);
  controls.update();
  remember();
}

function remember() {
  const p = camera.position.toArray(), t = controls.target.toArray();
  if (![...p, ...t].every(Number.isFinite)) return;
  state.cams[shown()] = { p, t };
  save();
}

let saveT = 0;
controls.addEventListener("change", () => { render(); clearTimeout(saveT); saveT = setTimeout(remember, 300); });

function render() {
  if (!loaded) return;
  const w = host.clientWidth, h = host.clientHeight;
  if (!w || !h) return;
  // a view left broken (camera or section not finite, e.g. switched while the pieces were
  // being replaced) is reset rather than failing on every frame
  const bad = (v) => !Number.isFinite(v.x) || !Number.isFinite(v.y) || !Number.isFinite(v.z);
  if (bad(camera.position) || bad(controls.target) || bad(clip.normal) || !Number.isFinite(clip.constant)) {
    clip.normal.set(0, 0, -1); clip.constant = 1e9;
    camera.position.set(-600, -800, 600); controls.target.set(0, 0, 0);
    frame(); section();
  }
  try {
    renderer.render(scene, camera);
  } catch (e) {
    console.warn("3D view: render failed, view reset", e);
    state.cams = {}; state.section.axis = ""; save();
    clip.normal.set(0, 0, -1); clip.constant = 1e9;
    return;
  }
  if (shown() !== "exploded") return;
  const v = new THREE.Vector3();
  for (const p of pieces) {
    v.copy(p.centre).add(p.mesh.position);
    // a piece the section removes (its centre on the cut side) loses its label
    const cutAway = clip.distanceToPoint(v) < 0 && !groups.exploded.children.every((m) => !m.material.clippingPlanes.length);
    v.project(camera);
    const hidden = v.z > 1 || v.z < -1 || cutAway;
    p.label.style.display = hidden ? "none" : "";
    p.label.style.transform = `translate(${((v.x + 1) / 2) * w}px, ${((1 - v.y) / 2) * h}px) translate(-50%, -50%)`;
  }
}

function resize() {
  const w = host.clientWidth, h = host.clientHeight;
  if (!w || !h) return;
  renderer.setSize(w, h, false);
  camera.aspect = w / h;
  camera.updateProjectionMatrix();
  render();
}
new ResizeObserver(resize).observe(host);

$("v3mode-md").onclick = () => { state.mode = "model"; apply(false); };
$("v3mode-ex").onclick = () => { state.mode = "exploded"; apply(false); };
$("v3secax").onchange = () => { state.section.axis = $("v3secax").value; apply(false); };
$("v3secpos").addEventListener("input", () => { state.section.pos = +$("v3secpos").value; section(); save(); render(); });
$("v3secflip").onchange = () => { state.section.flip = $("v3secflip").checked; section(); save(); render(); };
$("v3mode-pl").onclick = () => { state.mode = "plates"; apply(false); };
$("v3prev").onclick = () => { if (state.plate > 1) { state.plate--; apply(false); } };
$("v3next").onclick = () => { if (state.plate < plateMeshes.length) { state.plate++; apply(false); } };
$("v3fit").onclick = () => { frame(); render(); };
// the view as a PNG, labels drawn in
$("v3save").onclick = () => {
  render();
  const src = renderer.domElement, c = document.createElement("canvas");
  c.width = src.width; c.height = src.height;
  const x = c.getContext("2d"), k = src.width / Math.max(host.clientWidth, 1);
  x.drawImage(src, 0, 0);
  if (shown() === "exploded") {
    x.font = `600 ${Math.round(11 * k)}px system-ui, sans-serif`; x.textAlign = "center"; x.textBaseline = "middle";
    const v = new THREE.Vector3();
    for (const p of pieces) {
      v.copy(p.centre).add(p.mesh.position).project(camera);
      if (v.z > 1 || v.z < -1 || !p.label.isConnected) continue;
      const px = ((v.x + 1) / 2) * c.width, py = ((1 - v.y) / 2) * c.height, t = p.label.textContent, w = x.measureText(t).width + 8 * k;
      x.fillStyle = "rgba(255,255,255,.85)"; x.fillRect(px - w / 2, py - 8 * k, w, 16 * k);
      x.strokeStyle = "#333"; x.strokeRect(px - w / 2, py - 8 * k, w, 16 * k);
      x.fillStyle = "#111"; x.fillText(t, px, py);
    }
  } else if (shown() === "plates") {
    x.font = `600 ${Math.round(14 * k)}px system-ui, sans-serif`; x.fillStyle = "#111";
    x.fillText($("v3plate").textContent, 12 * k, 22 * k);
  }
  c.toBlob((b) => {
    const a = document.createElement("a");
    a.href = URL.createObjectURL(b);
    a.download = `${(state.model.split("|")[0] || "model").replace(/\.stl$/i, "")}_${shown() === "plates" ? "plate_" + String(state.plate).padStart(2, "0") : shown()}.png`;
    a.click();
    setTimeout(() => URL.revokeObjectURL(a.href), 2000);
  }, "image/png");
};
$("explode").addEventListener("input", () => { state.explode = +$("explode").value; apply(false); });

window.r2pView = { load, loadModel };
if (window.r2pPendingModel) { loadModel(window.r2pPendingModel.model, window.r2pPendingModel.report); window.r2pPendingModel = null; }
if (window.r2pPendingView) { load(window.r2pPendingView); window.r2pPendingView = null; }
