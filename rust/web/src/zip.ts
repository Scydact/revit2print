// A stored (uncompressed) ZIP built in the page, like core/src/zip.rs: the Files tab packs
// any group of output files on demand. The parts are kept as they are (a Blob of slices),
// so a large ZIP costs no extra copy. Entries and the archive must stay under 4 GB (no ZIP64).

const TABLE = (() => {
  const t = new Uint32Array(256);
  for (let n = 0; n < 256; n++) {
    let c = n;
    for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    t[n] = c >>> 0;
  }
  return t;
})();

export function crc32(d: Uint8Array) {
  let c = 0xffffffff;
  for (let i = 0; i < d.length; i++) c = TABLE[(c ^ d[i]) & 0xff] ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
}

// crc per file, computed once (the same file goes into several ZIPs)
const crcs = new WeakMap<Uint8Array, number>();
const crcOf = (d: Uint8Array) => { let c = crcs.get(d); if (c === undefined) { c = crc32(d); crcs.set(d, c); } return c; };

export function zipBlob(entries: [string, Uint8Array][]): Blob {
  const enc = new TextEncoder();
  const parts: BlobPart[] = [], central: Uint8Array[] = [];
  let off = 0;
  for (const [name, data] of entries) {
    const nb = enc.encode(name), crc = crcOf(data);
    const h = new DataView(new ArrayBuffer(30));
    h.setUint32(0, 0x04034b50, true); h.setUint16(4, 20, true); h.setUint16(6, 0x0800, true); h.setUint16(8, 0, true);
    h.setUint32(10, 0, true); h.setUint32(14, crc, true); h.setUint32(18, data.length, true); h.setUint32(22, data.length, true);
    h.setUint16(26, nb.length, true); h.setUint16(28, 0, true);
    parts.push(h.buffer, nb as BlobPart, data as BlobPart);
    const c = new DataView(new ArrayBuffer(46));
    c.setUint32(0, 0x02014b50, true); c.setUint16(4, 20, true); c.setUint16(6, 20, true); c.setUint16(8, 0x0800, true); c.setUint16(10, 0, true);
    c.setUint32(12, 0, true); c.setUint32(16, crc, true); c.setUint32(20, data.length, true); c.setUint32(24, data.length, true);
    c.setUint16(28, nb.length, true); c.setUint32(42, off, true);
    const cb = new Uint8Array(46 + nb.length); cb.set(new Uint8Array(c.buffer)); cb.set(nb, 46);
    central.push(cb);
    off += 30 + nb.length + data.length;
  }
  const csize = central.reduce((a, b) => a + b.length, 0);
  const e = new DataView(new ArrayBuffer(22));
  e.setUint32(0, 0x06054b50, true); e.setUint16(8, entries.length, true); e.setUint16(10, entries.length, true);
  e.setUint32(12, csize, true); e.setUint32(16, off, true);
  return new Blob([...parts, ...(central as BlobPart[]), e.buffer], { type: "application/zip" });
}

/// Saves a Blob as a file.
export function save(blob: Blob, name: string) {
  const u = URL.createObjectURL(blob);
  const a = document.createElement("a"); a.href = u; a.download = name; a.click();
  setTimeout(() => URL.revokeObjectURL(u), 60_000);
}
