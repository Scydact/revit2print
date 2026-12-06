//! Minimal ZIP writer (stored or deflated entries) for 3MF files and in-browser output.

const CRC_TABLE: [u32; 256] = {
    let mut t = [0u32; 256];
    let mut n = 0;
    while n < 256 {
        let mut c = n as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 { 0xEDB88320 ^ (c >> 1) } else { c >> 1 };
            k += 1;
        }
        t[n] = c;
        n += 1;
    }
    t
};

/// CRC-32 of `data` following data with CRC `crc` (0 to start).
pub fn crc32_update(crc: u32, data: &[u8]) -> u32 {
    let mut c = !crc;
    for &b in data {
        c = CRC_TABLE[((c ^ b as u32) & 0xFF) as usize] ^ (c >> 8);
    }
    !c
}

pub fn crc32(data: &[u8]) -> u32 {
    crc32_update(0, data)
}

/// An entry with its checksum and compressed body worked out (the slow part, on any thread),
/// ready to add in order.
pub struct Packed {
    name: String,
    crc: u32,
    raw_len: usize,
    body: Vec<u8>,
    deflated: bool,
}

/// A deflated entry written piece by piece, so its uncompressed data (a 3MF model of millions
/// of triangles) is never held whole: only the compressed body grows.
pub struct Deflater {
    name: String,
    c: Box<miniz_oxide::deflate::core::CompressorOxide>,
    pending: Vec<u8>,
    body: Vec<u8>,
    crc: u32,
    raw_len: usize,
}

impl Deflater {
    const BATCH: usize = 1 << 20;

    pub fn new(name: &str, level: u8) -> Deflater {
        use miniz_oxide::deflate::core::{create_comp_flags_from_zip_params, CompressorOxide};
        let flags = create_comp_flags_from_zip_params(level.into(), 0, 0);
        Deflater { name: name.to_string(), c: Box::new(CompressorOxide::new(flags)), pending: Vec::with_capacity(Self::BATCH + (64 << 10)), body: vec![], crc: 0, raw_len: 0 }
    }

    pub fn write(&mut self, data: &[u8]) {
        self.crc = crc32_update(self.crc, data);
        self.raw_len += data.len();
        self.pending.extend_from_slice(data);
        if self.pending.len() >= Self::BATCH {
            self.run(miniz_oxide::deflate::core::TDEFLFlush::None);
        }
    }

    pub fn write_str(&mut self, s: &str) {
        self.write(s.as_bytes());
    }

    fn run(&mut self, flush: miniz_oxide::deflate::core::TDEFLFlush) {
        use miniz_oxide::deflate::core::{compress, TDEFLFlush, TDEFLStatus};
        let mut input = &self.pending[..];
        let mut out = [0u8; 64 << 10];
        loop {
            let (status, used, wrote) = compress(&mut self.c, input, &mut out, flush);
            self.body.extend_from_slice(&out[..wrote]);
            input = &input[used..];
            match status {
                TDEFLStatus::Done => break,
                TDEFLStatus::Okay if input.is_empty() && wrote < out.len() && flush != TDEFLFlush::Finish => break,
                TDEFLStatus::Okay => {}
                _ => panic!("deflate failed"),
            }
        }
        self.pending.clear();
    }

    /// The entry, ready for `ZipWriter::add_packed`.
    pub fn finish(mut self) -> Packed {
        self.run(miniz_oxide::deflate::core::TDEFLFlush::Finish);
        Packed { name: self.name, crc: self.crc, raw_len: self.raw_len, body: self.body, deflated: true }
    }
}

#[derive(Default)]
pub struct ZipWriter {
    pub buf: Vec<u8>,
    central: Vec<u8>,
    n: u16,
}

impl ZipWriter {
    /// Store `data` uncompressed.
    pub fn add(&mut self, name: &str, data: &[u8]) {
        self.entry(name, data, None);
    }

    /// Deflate `data` (level 1 to 9; 3 is a good speed/size balance).
    pub fn add_deflated(&mut self, name: &str, data: &[u8], level: u8) {
        let c = miniz_oxide::deflate::compress_to_vec(data, level);
        if c.len() < data.len() {
            self.entry(name, data, Some(c));
        } else {
            self.entry(name, data, None);
        }
    }

    fn entry(&mut self, name: &str, data: &[u8], comp: Option<Vec<u8>>) {
        let crc = crc32(data);
        let deflated = comp.is_some();
        let body = comp.unwrap_or_else(|| data.to_vec());
        self.add_packed(Packed { name: name.to_string(), crc, raw_len: data.len(), body, deflated });
    }

    /// Adds an entry packed by `pack` (on any thread), in the order of the calls.
    pub fn add_packed(&mut self, p: Packed) {
        let Packed { name, crc, raw_len, body, deflated } = p;
        let off = self.buf.len() as u32;
        let nb = name.as_bytes();
        let method: u16 = if deflated { 8 } else { 0 };
        let data_len = raw_len;
        let le16 = |v: u16| v.to_le_bytes();
        let le32 = |v: u32| v.to_le_bytes();
        // local header
        self.buf.extend_from_slice(&le32(0x04034b50));
        self.buf.extend_from_slice(&le16(20));
        self.buf.extend_from_slice(&le16(0x0800)); // UTF-8 names
        self.buf.extend_from_slice(&le16(method));
        self.buf.extend_from_slice(&le16(0));
        self.buf.extend_from_slice(&le16(0x21));
        self.buf.extend_from_slice(&le32(crc));
        self.buf.extend_from_slice(&le32(body.len() as u32));
        self.buf.extend_from_slice(&le32(data_len as u32));
        self.buf.extend_from_slice(&le16(nb.len() as u16));
        self.buf.extend_from_slice(&le16(0));
        self.buf.extend_from_slice(nb);
        self.buf.extend_from_slice(&body);
        // central directory entry
        let c = &mut self.central;
        c.extend_from_slice(&le32(0x02014b50));
        c.extend_from_slice(&le16(20));
        c.extend_from_slice(&le16(20));
        c.extend_from_slice(&le16(0x0800));
        c.extend_from_slice(&le16(method));
        c.extend_from_slice(&le16(0));
        c.extend_from_slice(&le16(0x21));
        c.extend_from_slice(&le32(crc));
        c.extend_from_slice(&le32(body.len() as u32));
        c.extend_from_slice(&le32(data_len as u32));
        c.extend_from_slice(&le16(nb.len() as u16));
        c.extend_from_slice(&[0; 8]); // extra, comment, disk, internal attr
        c.extend_from_slice(&le32(0)); // external attr
        c.extend_from_slice(&le32(off));
        c.extend_from_slice(nb);
        self.n += 1;
    }

    pub fn finish(mut self) -> Vec<u8> {
        let off = self.buf.len() as u32;
        let len = self.central.len() as u32;
        self.buf.extend_from_slice(&self.central);
        self.buf.extend_from_slice(&0x06054b50u32.to_le_bytes());
        self.buf.extend_from_slice(&[0; 4]);
        self.buf.extend_from_slice(&self.n.to_le_bytes());
        self.buf.extend_from_slice(&self.n.to_le_bytes());
        self.buf.extend_from_slice(&len.to_le_bytes());
        self.buf.extend_from_slice(&off.to_le_bytes());
        self.buf.extend_from_slice(&[0; 2]);
        self.buf
    }
}

/// One entry of a ZIP being read: where its body starts and how it is stored.
pub struct Entry {
    pub name: String,
    method: u16,
    comp: u64,
    size: u64,
    local: u64,
}

/// A ZIP in memory, read through its central directory (stored and deflated entries,
/// ZIP64 sizes and offsets): enough for 3MF files from slicers and CAD programs.
pub struct ZipReader<'a> {
    data: &'a [u8],
    pub entries: Vec<Entry>,
}

fn u16_at(d: &[u8], i: usize) -> Option<u16> {
    d.get(i..i + 2).map(|b| u16::from_le_bytes([b[0], b[1]]))
}
fn u32_at(d: &[u8], i: usize) -> Option<u32> {
    d.get(i..i + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}
fn u64_at(d: &[u8], i: usize) -> Option<u64> {
    d.get(i..i + 8).map(|b| u64::from_le_bytes(b.try_into().unwrap()))
}

impl<'a> ZipReader<'a> {
    pub fn new(data: &'a [u8]) -> Result<ZipReader<'a>, String> {
        const BAD: &str = "not a ZIP file (a 3MF is a ZIP archive)";
        // end of central directory: the last signature within the final 64 KiB + 22 bytes
        let lo = data.len().saturating_sub(65_557);
        let eocd = (lo..data.len().saturating_sub(21)).rev().find(|&i| u32_at(data, i) == Some(0x0605_4b50)).ok_or(BAD)?;
        let mut count = u16_at(data, eocd + 10).ok_or(BAD)? as u64;
        let mut cd = u32_at(data, eocd + 16).ok_or(BAD)? as u64;
        // ZIP64: the locator just before points at the ZIP64 end record
        if eocd >= 20 && u32_at(data, eocd - 20) == Some(0x0706_4b50) {
            let r = u64_at(data, eocd - 12).ok_or(BAD)? as usize;
            if u32_at(data, r) == Some(0x0606_4b50) {
                count = u64_at(data, r + 32).ok_or(BAD)?;
                cd = u64_at(data, r + 48).ok_or(BAD)?;
            }
        }
        let mut entries = Vec::with_capacity(count.min(1 << 16) as usize);
        let mut i = cd as usize;
        for _ in 0..count {
            if u32_at(data, i) != Some(0x0201_4b50) {
                return Err("damaged ZIP: central directory entry not found".into());
            }
            let method = u16_at(data, i + 10).ok_or(BAD)?;
            let mut comp = u32_at(data, i + 20).ok_or(BAD)? as u64;
            let mut size = u32_at(data, i + 24).ok_or(BAD)? as u64;
            let (nl, el, cl) = (u16_at(data, i + 28).ok_or(BAD)? as usize, u16_at(data, i + 30).ok_or(BAD)? as usize, u16_at(data, i + 32).ok_or(BAD)? as usize);
            let mut local = u32_at(data, i + 42).ok_or(BAD)? as u64;
            let name = String::from_utf8_lossy(data.get(i + 46..i + 46 + nl).ok_or(BAD)?).into_owned();
            // ZIP64 extra field: the 64-bit values of the fields set to 0xFFFFFFFF, in order
            let mut x = i + 46 + nl;
            let xe = x + el;
            while x + 4 <= xe {
                let (id, len) = (u16_at(data, x).ok_or(BAD)?, u16_at(data, x + 2).ok_or(BAD)? as usize);
                if id == 1 {
                    let mut k = x + 4;
                    for f in [&mut size, &mut comp, &mut local] {
                        if *f == 0xFFFF_FFFF {
                            *f = u64_at(data, k).ok_or(BAD)?;
                            k += 8;
                        }
                    }
                }
                x += 4 + len;
            }
            entries.push(Entry { name, method, comp, size, local });
            i = xe + cl;
        }
        Ok(ZipReader { data, entries })
    }

    /// The entry named `name` (case-insensitive, a leading "/" ignored), unpacked; None
    /// when there is no such entry.
    pub fn read(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
        let name = name.trim_start_matches('/');
        let Some(e) = self.entries.iter().find(|e| e.name.trim_start_matches('/').eq_ignore_ascii_case(name)) else { return Ok(None) };
        let bad = || format!("damaged ZIP entry {}", e.name);
        let l = e.local as usize;
        if u32_at(self.data, l) != Some(0x0403_4b50) {
            return Err(bad());
        }
        let start = l + 30 + u16_at(self.data, l + 26).ok_or_else(bad)? as usize + u16_at(self.data, l + 28).ok_or_else(bad)? as usize;
        let body = self.data.get(start..start + e.comp as usize).ok_or_else(bad)?;
        match e.method {
            0 => Ok(Some(body.to_vec())),
            8 => miniz_oxide::inflate::decompress_to_vec_with_limit(body, e.size.max(1) as usize).map(Some).map_err(|_| bad()),
            m => Err(format!("{}: ZIP compression method {m} is not supported (only stored and deflated)", e.name)),
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn crc_known() {
        assert_eq!(super::crc32(b"123456789"), 0xCBF43926);
    }

    #[test]
    fn reads_back_what_it_writes() {
        let mut z = super::ZipWriter::default();
        let xml = "<vertex x=\"1.5\"/>".repeat(5000);
        z.add("a/stored.txt", b"hello");
        z.add_deflated("3D/3dmodel.model", xml.as_bytes(), 6);
        let bytes = z.finish();
        let r = super::ZipReader::new(&bytes).unwrap();
        assert_eq!(r.entries.len(), 2);
        assert_eq!(r.read("/a/stored.txt").unwrap().unwrap(), b"hello");
        assert_eq!(r.read("3d/3DMODEL.model").unwrap().unwrap(), xml.as_bytes());
        assert!(r.read("missing").unwrap().is_none());
        assert!(super::ZipReader::new(b"solid x").is_err());
    }

    #[test]
    fn streamed_entry_reads_back() {
        // pieces of many sizes, past the compressor's batch several times
        let mut all = Vec::new();
        let mut d = super::Deflater::new("3D/3dmodel.model", 1);
        for i in 0..100_000u32 {
            let s = format!("  <vertex x=\"{}\" y=\"{}\" z=\"{}\"/>\n{}", i, i % 97, i as f32 / 7.0, "x".repeat((i % 13) as usize));
            d.write_str(&s);
            all.extend_from_slice(s.as_bytes());
        }
        let p = d.finish();
        assert!(all.len() > 3 << 20);
        assert_eq!((p.crc, p.raw_len), (super::crc32(&all), all.len()));
        assert!(p.body.len() < all.len() / 3);
        let mut z = super::ZipWriter::default();
        z.add_packed(p);
        let bytes = z.finish();
        assert_eq!(super::ZipReader::new(&bytes).unwrap().read("3D/3dmodel.model").unwrap().unwrap(), all);
        // and an empty one
        let mut z = super::ZipWriter::default();
        z.add_packed(super::Deflater::new("e", 1).finish());
        assert_eq!(super::ZipReader::new(&z.finish()).unwrap().read("e").unwrap().unwrap(), b"");
    }
}

#[cfg(test)]
mod file_test {
    /// R2P_ZIP_OUT=path cargo test -p r2p-core zip_to_file  (then check with an external unzip)
    #[test]
    fn zip_to_file() {
        let Ok(p) = std::env::var("R2P_ZIP_OUT") else { return };
        let mut z = super::ZipWriter::default();
        z.add("root/report.json", b"{\"ok\": true}\n");
        z.add("root/parts/P01.stl", &vec![7u8; 100_000]);
        z.add_deflated("root/3d.xml", "<vertex x=\"1.5\"/>".repeat(5000).as_bytes(), 3);
        std::fs::write(p, z.finish()).unwrap();
    }
}
