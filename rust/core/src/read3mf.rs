//! 3MF input: the triangles of the build items, placed by their transforms, in mm.
//! A slicer project with plates (Bambu Studio, OrcaSlicer: Metadata/model_settings.config)
//! gives only plate 1; the other plates are not read yet. Objects may be meshes or
//! components (also from other model files of the package, the production extension's
//! p:path). Modifier, negative and support parts of a project are left out.

use crate::zip::ZipReader;
use std::collections::{HashMap, HashSet};

/// Row-vector affine transform as 3MF writes it: m00 m01 m02 m10 m11 m12 m20 m21 m22 m30 m31 m32.
type M = [f64; 12];
const ID: M = [1., 0., 0., 0., 1., 0., 0., 0., 1., 0., 0., 0.];

/// `a` then `b`.
fn mul(a: &M, b: &M) -> M {
    let mut r = [0.0; 12];
    for i in 0..4 {
        for j in 0..3 {
            let mut s = if i == 3 { b[9 + j] } else { 0.0 };
            for k in 0..3 {
                s += a[i * 3 + k] * b[k * 3 + j];
            }
            r[i * 3 + j] = s;
        }
    }
    r
}

fn det(m: &M) -> f64 {
    m[0] * (m[4] * m[8] - m[5] * m[7]) - m[1] * (m[3] * m[8] - m[5] * m[6]) + m[2] * (m[3] * m[7] - m[4] * m[6])
}

fn parse_m(s: Option<&str>) -> Result<M, String> {
    let Some(s) = s else { return Ok(ID) };
    let v: Vec<f64> = s.split_whitespace().filter_map(|x| x.parse().ok()).collect();
    v.try_into().map_err(|_| format!("3MF: transform '{s}' is not 12 numbers"))
}

/// One tag of an XML text: its name (namespace prefix dropped), its attribute text, and
/// whether it opens, closes, or both (`<a/>`).
struct Tag<'a> {
    name: &'a str,
    attrs: &'a str,
    open: bool,
    close: bool,
}

/// The tags of `xml` in order; text, comments and declarations skipped.
fn tags(xml: &str) -> impl Iterator<Item = Tag<'_>> {
    let b = xml.as_bytes();
    let mut i = 0;
    std::iter::from_fn(move || loop {
        let s = i + b.get(i..)?.iter().position(|&c| c == b'<')?;
        if b[s..].starts_with(b"<!--") {
            i = s + 4 + xml[s + 4..].find("-->")? + 3;
            continue;
        }
        // the end of the tag: the first '>' outside quotes
        let mut q = 0u8;
        let mut e = s + 1;
        while e < b.len() {
            let c = b[e];
            if q != 0 {
                if c == q {
                    q = 0;
                }
            } else if c == b'"' || c == b'\'' {
                q = c;
            } else if c == b'>' {
                break;
            }
            e += 1;
        }
        i = e + 1;
        if matches!(b.get(s + 1), Some(b'?' | b'!')) {
            continue;
        }
        let close = b.get(s + 1) == Some(&b'/');
        let body = &xml[s + 1 + close as usize..e.min(b.len())];
        let selfclose = body.ends_with('/');
        let body = body.trim_end_matches('/');
        let n = body.find(|c: char| c.is_whitespace()).unwrap_or(body.len());
        let name = body[..n].rsplit(':').next().unwrap();
        return Some(Tag { name, attrs: &body[n..], open: !close, close: close || selfclose });
    })
}

/// An attribute's value (`key` without prefix matches `pfx:key` too), with the five XML
/// entities decoded when there are any.
fn attr<'a>(attrs: &'a str, key: &str) -> Option<std::borrow::Cow<'a, str>> {
    let b = attrs.as_bytes();
    let mut i = 0;
    while i < b.len() {
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        let k0 = i;
        while i < b.len() && b[i] != b'=' && !b[i].is_ascii_whitespace() {
            i += 1;
        }
        let k = &attrs[k0..i];
        while i < b.len() && (b[i] == b'=' || b[i].is_ascii_whitespace()) {
            i += 1;
        }
        let q = *b.get(i)?;
        if q != b'"' && q != b'\'' {
            return None;
        }
        let v0 = i + 1;
        let v1 = v0 + b[v0..].iter().position(|&c| c == q)?;
        i = v1 + 1;
        if k == key || k.rsplit(':').next() == Some(key) {
            let v = &attrs[v0..v1];
            return Some(if v.contains('&') {
                v.replace("&quot;", "\"").replace("&apos;", "'").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&").into()
            } else {
                v.into()
            });
        }
    }
    None
}

fn num<T: std::str::FromStr>(attrs: &str, key: &str, what: &str) -> Result<T, String> {
    attr(attrs, key).and_then(|v| v.trim().parse().ok()).ok_or_else(|| format!("3MF: a {what} without a valid {key}"))
}

struct Comp {
    id: u32,
    path: Option<String>,
    m: M,
}

#[derive(Default)]
struct Obj {
    p: Vec<[f64; 3]>,
    f: Vec<[u32; 3]>,
    comps: Vec<Comp>,
    /// "model" (or none): printed; "support", "other"...: left out
    printed: bool,
}

struct Item {
    id: u32,
    m: M,
    printable: bool,
}

/// One model file: unit to mm, objects, build items.
struct Model {
    mm: f64,
    objs: HashMap<u32, Obj>,
    items: Vec<Item>,
}

fn parse_model(xml: &str) -> Result<Model, String> {
    let mut m = Model { mm: 1.0, objs: HashMap::new(), items: vec![] };
    let mut cur: Option<(u32, Obj)> = None;
    for t in tags(xml) {
        match (t.name, t.open) {
            ("model", true) => {
                m.mm = match attr(t.attrs, "unit").as_deref().unwrap_or("millimeter") {
                    "micron" => 0.001,
                    "millimeter" => 1.0,
                    "centimeter" => 10.0,
                    "inch" => 25.4,
                    "foot" => 304.8,
                    "meter" => 1000.0,
                    u => return Err(format!("3MF: unknown unit '{u}'")),
                }
            }
            ("object", true) => {
                let id = num(t.attrs, "id", "object")?;
                let kind = attr(t.attrs, "type");
                cur = Some((id, Obj { printed: kind.as_deref().is_none_or(|k| k == "model"), ..Obj::default() }));
                if t.close {
                    let (id, o) = cur.take().unwrap();
                    m.objs.insert(id, o);
                }
            }
            ("object", false) => {
                if let Some((id, o)) = cur.take() {
                    m.objs.insert(id, o);
                }
            }
            ("vertex", true) => {
                if let Some((_, o)) = &mut cur {
                    o.p.push([num(t.attrs, "x", "vertex")?, num(t.attrs, "y", "vertex")?, num(t.attrs, "z", "vertex")?]);
                }
            }
            ("triangle", true) => {
                if let Some((_, o)) = &mut cur {
                    o.f.push([num(t.attrs, "v1", "triangle")?, num(t.attrs, "v2", "triangle")?, num(t.attrs, "v3", "triangle")?]);
                }
            }
            ("component", true) => {
                if let Some((_, o)) = &mut cur {
                    o.comps.push(Comp { id: num(t.attrs, "objectid", "component")?, path: attr(t.attrs, "path").map(|p| p.into_owned()), m: parse_m(attr(t.attrs, "transform").as_deref())? });
                }
            }
            ("item", true) => {
                m.items.push(Item {
                    id: num(t.attrs, "objectid", "build item")?,
                    m: parse_m(attr(t.attrs, "transform").as_deref())?,
                    printable: attr(t.attrs, "printable").as_deref() != Some("0"),
                });
            }
            _ => {}
        }
    }
    Ok(m)
}

/// Slicer project data: the build items (object id, instance) on each plate in plate order,
/// and the parts (object id, component object id) that are not printed (modifiers, negative
/// parts, support blockers and enforcers).
#[derive(Default)]
struct Project {
    plates: Vec<(u32, Vec<(u32, usize)>)>,
    not_printed: HashSet<(u32, u32)>,
}

fn parse_project(xml: &str) -> Project {
    let mut pr = Project::default();
    let (mut in_plate, mut in_inst) = (false, false);
    let (mut plate_id, mut inst_obj, mut inst_no) = (0u32, None::<u32>, 0usize);
    let mut obj: Option<u32> = None;
    for t in tags(xml) {
        match (t.name, t.open) {
            ("plate", true) => {
                in_plate = true;
                plate_id = 0;
                pr.plates.push((0, vec![]));
            }
            ("plate", false) => in_plate = false,
            ("model_instance", true) => {
                (in_inst, inst_obj, inst_no) = (true, None, 0);
            }
            ("model_instance", false) => {
                in_inst = false;
                if let (Some(o), Some(p)) = (inst_obj, pr.plates.last_mut()) {
                    p.1.push((o, inst_no));
                }
            }
            ("object", true) if !in_plate => obj = attr(t.attrs, "id").and_then(|v| v.parse().ok()),
            ("part", true) => {
                if let (Some(o), Some(id)) = (obj, attr(t.attrs, "id").and_then(|v| v.parse().ok())) {
                    if attr(t.attrs, "subtype").as_deref().is_some_and(|s| s != "normal_part") {
                        pr.not_printed.insert((o, id));
                    }
                }
            }
            ("metadata", true) if in_plate => {
                let (k, v) = (attr(t.attrs, "key"), attr(t.attrs, "value"));
                let v = v.as_deref().and_then(|v| v.trim().parse::<u64>().ok());
                match (k.as_deref(), v, in_inst) {
                    (Some("plater_id"), Some(v), false) => plate_id = v as u32,
                    (Some("object_id"), Some(v), true) => inst_obj = Some(v as u32),
                    (Some("instance_id"), Some(v), true) => inst_no = v as usize,
                    _ => {}
                }
                if let Some(p) = pr.plates.last_mut() {
                    p.0 = plate_id;
                }
            }
            _ => {}
        }
    }
    pr.plates.sort_by_key(|p| p.0);
    pr
}

/// The triangles (mm, 9 floats each) of the build items of a 3MF package: plate 1 when it is
/// a slicer project with plates. Also a line for the log saying what was read.
pub fn read_3mf(data: &[u8]) -> Result<(Vec<[f32; 9]>, String), String> {
    let z = ZipReader::new(data)?;
    let text = |name: &str| -> Result<Option<String>, String> { Ok(z.read(name)?.map(|b| String::from_utf8_lossy(&b).into_owned())) };
    // the root model: named by the package relationships, else the usual path
    let mut root = "3D/3dmodel.model".to_string();
    if let Some(rels) = text("_rels/.rels")? {
        for t in tags(&rels) {
            if t.name == "Relationship" && attr(t.attrs, "Type").is_some_and(|ty| ty.ends_with("/3dmodel")) {
                if let Some(target) = attr(t.attrs, "Target") {
                    root = target.trim_start_matches('/').to_string();
                }
            }
        }
    }
    let xml = text(&root)?.ok_or_else(|| format!("3MF: no model part ({root}) in the package"))?;
    let mut files: HashMap<String, Model> = HashMap::new();
    let top = parse_model(&xml)?;
    drop(xml);
    let mm = top.mm;
    let pr = match text("Metadata/model_settings.config")? {
        Some(x) => parse_project(&x),
        None => Project::default(),
    };

    // build items to read: those on plate 1, or every printable one
    let mut seen: HashMap<u32, usize> = HashMap::new();
    let inst: Vec<usize> = top.items.iter().map(|it| { let n = seen.entry(it.id).or_default(); *n += 1; *n - 1 }).collect();
    let (pick, note): (Vec<usize>, String) = if let Some((pid, on)) = pr.plates.first().filter(|p| !p.1.is_empty()) {
        let on: HashSet<(u32, usize)> = on.iter().copied().collect();
        let pick: Vec<usize> = (0..top.items.len()).filter(|&i| on.contains(&(top.items[i].id, inst[i]))).collect();
        let n = pr.plates.len();
        (pick, format!("3MF: plate {pid}{}: ", if n > 1 { format!(" of {n} (the other plates are not read yet)") } else { String::new() }))
    } else {
        ((0..top.items.len()).filter(|&i| top.items[i].printable).collect(), "3MF: ".to_string())
    };
    if pick.is_empty() {
        return Err(if pr.plates.is_empty() { "3MF: the build has no objects to print".into() } else { "3MF: plate 1 has no objects".into() });
    }

    // objects, components followed into other model files of the package
    fn emit(
        z: &ZipReader, files: &mut HashMap<String, Model>, top: &Model, path: Option<&str>, id: u32, m: &M, owner: u32, skip: &HashSet<(u32, u32)>,
        depth: usize, out: &mut Vec<[f32; 9]>,
    ) -> Result<(), String> {
        if depth > 32 {
            return Err("3MF: components nested too deep (a loop?)".into());
        }
        if let Some(p) = path {
            let p = p.trim_start_matches('/').to_string();
            if !files.contains_key(&p) {
                let x = z.read(&p)?.ok_or_else(|| format!("3MF: component file {p} is missing"))?;
                let model = parse_model(&String::from_utf8_lossy(&x))?;
                files.insert(p.clone(), model);
            }
        }
        // a component's own file, else the file of its parent (the root one at the top)
        let comps: Vec<(u32, Option<String>, M)>;
        {
            let model = match path { Some(p) => &files[p.trim_start_matches('/')], None => top };
            let o = model.objs.get(&id).ok_or_else(|| format!("3MF: object {id} is missing"))?;
            if !o.printed {
                return Ok(());
            }
            let s = model.mm / top.mm; // units of a component file, in the root file's units
            let flip = det(m) < 0.0;
            for t in &o.f {
                let mut v = [0f32; 9];
                for (k, &i) in t.iter().enumerate() {
                    let p = o.p.get(i as usize).ok_or_else(|| format!("3MF: object {id} has a triangle on a missing vertex"))?;
                    let p = [p[0] * s, p[1] * s, p[2] * s];
                    let k = if flip { 2 - k } else { k };
                    for j in 0..3 {
                        v[k * 3 + j] = ((p[0] * m[j] + p[1] * m[3 + j] + p[2] * m[6 + j] + m[9 + j]) * top.mm) as f32;
                    }
                }
                out.push(v);
            }
            comps = o.comps.iter().filter(|c| !(depth == 0 && skip.contains(&(owner, c.id)))).map(|c| (c.id, c.path.clone().or_else(|| path.map(String::from)), c.m)).collect();
        }
        for (cid, cpath, cm) in comps {
            emit(z, files, top, cpath.as_deref(), cid, &mul(&cm, m), owner, skip, depth + 1, out)?;
        }
        Ok(())
    }
    let mut out = vec![];
    for &i in &pick {
        let it = &top.items[i];
        emit(&z, &mut files, &top, None, it.id, &it.m, it.id, &pr.not_printed, 0, &mut out)?;
    }
    if out.is_empty() {
        return Err("3MF: the objects to print have no triangles".into());
    }
    let unit = if mm == 1.0 { String::new() } else { format!(", converted to mm from {}", match mm { x if x == 1000.0 => "metres", x if x == 10.0 => "centimetres", x if x == 25.4 => "inches", x if x == 304.8 => "feet", _ => "microns" }) };
    let msg = format!("{note}{} object(s), {} triangles{unit}", pick.len(), out.len());
    Ok((out, msg))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::zip::ZipWriter;

    const CUBE: &str = r#"<mesh><vertices><vertex x="0" y="0" z="0"/><vertex x="1" y="0" z="0"/><vertex x="0" y="1" z="0"/><vertex x="0" y="0" z="1"/></vertices>
        <triangles><triangle v1="0" v2="2" v3="1"/><triangle v1="0" v2="1" v3="3"/><triangle v1="0" v2="3" v3="2"/><triangle v1="1" v2="2" v3="3"/></triangles></mesh>"#;

    fn pkg(model: &str, config: Option<&str>) -> Vec<u8> {
        let mut z = ZipWriter::default();
        z.add("_rels/.rels", br#"<Relationships><Relationship Target="/3D/3dmodel.model" Id="rel0" Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel"/></Relationships>"#);
        z.add_deflated("3D/3dmodel.model", model.as_bytes(), 6);
        if let Some(c) = config {
            z.add("Metadata/model_settings.config", c.as_bytes());
        }
        z.finish()
    }

    #[test]
    fn items_are_placed_by_their_transforms_and_units() {
        let model = format!(r#"<?xml version="1.0"?><model unit="centimeter" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02">
            <resources><object id="1" type="model">{CUBE}</object>
            <object id="2" type="model"><components><component objectid="1" transform="1 0 0 0 1 0 0 0 1 5 0 0"/></components></object></resources>
            <build><item objectid="2" transform="1 0 0 0 1 0 0 0 1 0 0 10"/><item objectid="1" printable="0"/></build></model>"#);
        let (t, note) = read_3mf(&pkg(&model, None)).unwrap();
        assert_eq!(t.len(), 4);
        // vertex (1,0,0) cm -> +5 x, +10 z -> (60, 0, 100) mm
        assert!(t.iter().any(|v| v.chunks(3).any(|p| p == [60.0, 0.0, 100.0])));
        assert!(note.contains("1 object(s)") && note.contains("centimetres"), "{note}");
    }

    #[test]
    fn a_project_gives_plate_one_only() {
        let model = format!(r#"<model unit="millimeter"><resources><object id="1" type="model">{CUBE}</object>
            <object id="2" type="model"><components><component objectid="1"/></components></object>
            <object id="3" type="model">{CUBE}</object>
            <object id="4" type="model"><components><component objectid="3"/></components></object></resources>
            <build><item objectid="2"/><item objectid="4" transform="1 0 0 0 1 0 0 0 1 300 0 0"/><item objectid="4" transform="-1 0 0 0 1 0 0 0 1 400 0 0"/></build></model>"#);
        let cfg = r#"<config><object id="4"><part id="3" subtype="normal_part"/></object>
            <plate><metadata key="plater_id" value="2"/><model_instance><metadata key="object_id" value="2"/><metadata key="instance_id" value="0"/></model_instance></plate>
            <plate><metadata key="plater_id" value="1"/><model_instance><metadata key="object_id" value="4"/><metadata key="instance_id" value="1"/></model_instance></plate></config>"#;
        let (t, note) = read_3mf(&pkg(&model, Some(cfg))).unwrap();
        // the second instance of object 4 (mirrored: winding turned back), on plate 1
        assert_eq!(t.len(), 4);
        assert!(t.iter().all(|v| v.chunks(3).all(|p| p[0] >= 398.9 && p[0] <= 400.1)));
        let first = t[0];
        let n = |v: [f32; 9]| { let (a, b) = ([v[3] - v[0], v[4] - v[1], v[5] - v[2]], [v[6] - v[0], v[7] - v[1], v[8] - v[2]]); a[0] * b[1] - a[1] * b[0] };
        assert!(n(first) < 0.0, "bottom face still faces down after the mirror");
        assert!(note.starts_with("3MF: plate 1 of 2"), "{note}");
    }

    #[test]
    fn modifier_parts_are_left_out() {
        let model = format!(r#"<model><resources><object id="1" type="model">{CUBE}</object><object id="5" type="model">{CUBE}</object>
            <object id="2" type="model"><components><component objectid="1"/><component objectid="5"/></components></object></resources>
            <build><item objectid="2"/></build></model>"#);
        let cfg = r#"<config><object id="2"><part id="1" subtype="normal_part"/><part id="5" subtype="modifier_part"/></object></config>"#;
        assert_eq!(read_3mf(&pkg(&model, Some(cfg))).unwrap().0.len(), 4);
    }

    #[test]
    fn not_a_3mf() {
        assert!(read_3mf(b"solid nothing").is_err());
        assert!(read_3mf(&pkg("<model><resources/><build/></model>", None)).is_err());
    }
}
