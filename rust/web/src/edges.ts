// Sharp-edge outlines of a mesh, as three's EdgesGeometry draws them: corners merged by position
// (to 1e-4), an edge drawn when its two faces meet at more than `angle` degrees or when it has
// one face. EdgesGeometry keys every edge by a string, and takes 11.8 s on the reference model's
// cleaned mesh (5M triangles, WebKitGTK; Tested), blocking the page after each Clean. Here: a
// numeric hash for the corners and each vertex's edges in one bucket, so no strings and no map.

import * as THREE from "three";

export function sharpEdges(g: THREE.BufferGeometry, angle = 1): THREE.BufferGeometry {
  const pos = g.getAttribute("position").array as ArrayLike<number>;
  const ix = g.getIndex()?.array as ArrayLike<number> | undefined;
  const nv = pos.length / 3;
  const nt = Math.floor((ix ? ix.length : nv) / 3);

  // corners merged by position (rounded to 1e-4, as EdgesGeometry): vertex -> unique id
  let cap = 2;
  while (cap < 2 * nv) cap *= 2;
  const table = new Int32Array(cap).fill(-1);
  const q = new Float64Array(3 * nv);
  const rep = new Int32Array(nv); // unique id -> a vertex at that position
  const id = new Int32Array(nv);
  let nu = 0;
  for (let v = 0; v < nv; v++) {
    const x = Math.round(pos[3 * v] * 1e4), y = Math.round(pos[3 * v + 1] * 1e4), z = Math.round(pos[3 * v + 2] * 1e4);
    let h = (Math.imul(x | 0, 73856093) ^ Math.imul(y | 0, 19349663) ^ Math.imul(z | 0, 83492791)) & (cap - 1);
    for (;;) {
      const u = table[h];
      if (u < 0) {
        table[h] = nu; q[3 * nu] = x; q[3 * nu + 1] = y; q[3 * nu + 2] = z; rep[nu] = v; id[v] = nu++;
        break;
      }
      if (q[3 * u] === x && q[3 * u + 1] === y && q[3 * u + 2] === z) { id[v] = u; break; }
      h = (h + 1) & (cap - 1);
    }
  }

  // face normals; a face with two corners merged is left out (as EdgesGeometry)
  const tv = new Int32Array(3 * nt);
  const nrm = new Float32Array(3 * nt);
  const ok = new Uint8Array(nt);
  for (let t = 0; t < nt; t++) {
    const a = ix ? ix[3 * t] : 3 * t, b = ix ? ix[3 * t + 1] : 3 * t + 1, c = ix ? ix[3 * t + 2] : 3 * t + 2;
    const ua = id[a], ub = id[b], uc = id[c];
    tv[3 * t] = ua; tv[3 * t + 1] = ub; tv[3 * t + 2] = uc;
    if (ua === ub || ub === uc || uc === ua) continue;
    ok[t] = 1;
    const ux = pos[3 * b] - pos[3 * a], uy = pos[3 * b + 1] - pos[3 * a + 1], uz = pos[3 * b + 2] - pos[3 * a + 2];
    const wx = pos[3 * c] - pos[3 * a], wy = pos[3 * c + 1] - pos[3 * a + 1], wz = pos[3 * c + 2] - pos[3 * a + 2];
    const nx = uy * wz - uz * wy, ny = uz * wx - ux * wz, nz = ux * wy - uy * wx;
    const l = Math.hypot(nx, ny, nz);
    if (l > 0) { nrm[3 * t] = nx / l; nrm[3 * t + 1] = ny / l; nrm[3 * t + 2] = nz / l; }
  }

  // each edge in the bucket of its lower corner: (other corner, face)
  const start = new Int32Array(nu + 1);
  for (let t = 0; t < nt; t++) {
    if (!ok[t]) continue;
    for (let j = 0; j < 3; j++) start[Math.min(tv[3 * t + j], tv[3 * t + (j + 1) % 3]) + 1]++;
  }
  for (let u = 0; u < nu; u++) start[u + 1] += start[u];
  const fill = start.slice(0, nu);
  const other = new Int32Array(start[nu]), face = new Int32Array(start[nu]);
  for (let t = 0; t < nt; t++) {
    if (!ok[t]) continue;
    for (let j = 0; j < 3; j++) {
      const a = tv[3 * t + j], b = tv[3 * t + (j + 1) % 3], lo = a < b ? a : b;
      const k = fill[lo]++;
      other[k] = a < b ? b : a; face[k] = t;
    }
  }

  // pair the faces of each edge (in order, as EdgesGeometry): drawn when sharp or unpaired
  const thr = Math.cos(THREE.MathUtils.DEG2RAD * angle);
  const draw = new Uint8Array(other.length); // 1: draw this entry's edge
  const used = new Uint8Array(other.length);
  let n = 0;
  for (let u = 0; u < nu; u++) {
    for (let j = start[u]; j < start[u + 1]; j++) {
      if (used[j]) continue;
      used[j] = 1;
      let k = j + 1;
      while (k < start[u + 1] && (used[k] || other[k] !== other[j])) k++;
      if (k < start[u + 1]) {
        used[k] = 1;
        const f = 3 * face[j], e = 3 * face[k];
        if (nrm[f] * nrm[e] + nrm[f + 1] * nrm[e + 1] + nrm[f + 2] * nrm[e + 2] > thr) continue;
      }
      draw[j] = 1;
      n++;
    }
  }

  const out = new Float32Array(6 * n);
  let o = 0;
  for (let u = 0; u < nu; u++) {
    for (let j = start[u]; j < start[u + 1]; j++) {
      if (!draw[j]) continue;
      const a = rep[u], b = rep[other[j]];
      out[o++] = pos[3 * a]; out[o++] = pos[3 * a + 1]; out[o++] = pos[3 * a + 2];
      out[o++] = pos[3 * b]; out[o++] = pos[3 * b + 1]; out[o++] = pos[3 * b + 2];
    }
  }
  const r = new THREE.BufferGeometry();
  r.setAttribute("position", new THREE.Float32BufferAttribute(out, 3));
  return r;
}
