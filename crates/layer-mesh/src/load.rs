//! STL (binary and ASCII) and OBJ loading.
//!
//! Every parser is bounded: byte length, triangle count, vertex count, line
//! length, polygon arity and coordinate magnitude. Parsers return errors
//! instead of panicking on malformed input. Loading participates in welding
//! by coincident position (1e-5 mm), so downstream topology work sees an
//! indexed mesh.

use crate::mesh::{Mesh, MeshBuilder};
use layer_geom::vec::Vec3;

/// Maximum absolute coordinate accepted from an import, in millimetres.
pub const MAX_COORD: f64 = 1.0e7;

/// Hard limits applied to every parse.
#[derive(Debug, Clone, Copy)]
pub struct LoadLimits {
    pub max_triangles: usize,
    pub max_vertices: usize,
    pub max_bytes: usize,
    pub max_line_bytes: usize,
    pub max_face_vertices: usize,
}

impl Default for LoadLimits {
    fn default() -> Self {
        LoadLimits {
            max_triangles: 1_500_000,
            max_vertices: 4_500_000,
            max_bytes: 128 * 1024 * 1024,
            max_line_bytes: 64 * 1024,
            max_face_vertices: 4096,
        }
    }
}

/// Supported input formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeshFormat {
    StlBinary,
    StlAscii,
    Obj,
}

impl MeshFormat {
    pub fn name(self) -> &'static str {
        match self {
            MeshFormat::StlBinary => "binary STL",
            MeshFormat::StlAscii => "ASCII STL",
            MeshFormat::Obj => "OBJ",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            MeshFormat::StlBinary | MeshFormat::StlAscii => "stl",
            MeshFormat::Obj => "obj",
        }
    }
}

impl std::fmt::Display for MeshFormat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.name())
    }
}

/// A loading error. Messages never echo large chunks of the input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadError {
    TooLarge(String),
    Empty,
    Malformed(String),
    Unsupported(String),
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LoadError::TooLarge(what) => write!(f, "input exceeds limits: {what}"),
            LoadError::Empty => write!(f, "input contains no triangles"),
            LoadError::Malformed(s) => write!(f, "malformed input: {s}"),
            LoadError::Unsupported(s) => write!(f, "unsupported input: {s}"),
        }
    }
}

impl std::error::Error for LoadError {}

fn err<T>(msg: impl Into<String>) -> Result<T, LoadError> {
    Err(LoadError::Malformed(msg.into()))
}

fn parse_num(tok: &str) -> Result<f64, LoadError> {
    if tok.is_empty() || tok.len() > 32 {
        return err(format!("invalid number token of length {}", tok.len()));
    }
    let v: f64 = tok
        .parse()
        .map_err(|_| LoadError::Malformed(format!("invalid number '{tok}'")))?;
    if !v.is_finite() {
        return err("non-finite coordinate");
    }
    if v.abs() > MAX_COORD {
        return err("coordinate out of range");
    }
    Ok(v)
}

fn parse_index(tok: &str, vertex_count: usize) -> Result<usize, LoadError> {
    if tok.is_empty() || tok.len() > 20 {
        return err("invalid face index");
    }
    let raw: i64 = tok
        .parse()
        .map_err(|_| LoadError::Malformed(format!("invalid face index '{tok}'")))?;
    if raw == 0 {
        return err("face index 0 is invalid in OBJ");
    }
    let idx = if raw > 0 {
        raw - 1
    } else {
        vertex_count as i64 + raw
    };
    if idx < 0 || idx as usize >= vertex_count {
        return err(format!("face index {raw} out of range"));
    }
    Ok(idx as usize)
}

/// Detect the container format from bytes.
pub fn detect_format(data: &[u8], limits: LoadLimits) -> Result<MeshFormat, LoadError> {
    if data.len() < 3 {
        return Err(LoadError::Empty);
    }
    if data.len() >= 84 {
        let count = u32::from_le_bytes([data[80], data[81], data[82], data[83]]) as u64;
        if count > 0 && 84u64 + count * 50 == data.len() as u64 {
            // Exact size proves the container. The loader then reports a
            // TooLarge error if the count exceeds the configured limit.
            return Ok(MeshFormat::StlBinary);
        }
    }
    // Text detection. Leading whitespace and a UTF-8 BOM are tolerated.
    let start = data
        .iter()
        .position(|&b| !b.is_ascii_whitespace())
        .unwrap_or(data.len());
    let bytes = &data[start..];
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF][..]).unwrap_or(bytes);
    let looks_solid = starts_ascii_ci(bytes, b"solid");
    let has_facet = contains_ascii_ci(&bytes[..bytes.len().min(4096)], b"facet");
    if looks_solid && has_facet {
        return Ok(MeshFormat::StlAscii);
    }
    for kw in [
        &b"v "[..],
        &b"vn "[..],
        &b"vt "[..],
        &b"f "[..],
        &b"o "[..],
        &b"g "[..],
        &b"#"[..],
        &b"mtllib"[..],
    ] {
        if bytes.starts_with(kw) {
            return Ok(MeshFormat::Obj);
        }
    }
    if data.len() >= 84 {
        let count = u32::from_le_bytes([data[80], data[81], data[82], data[83]]) as u64;
        if count > 0
            && count <= limits.max_triangles as u64
            && 84u64 + count * 50 <= data.len() as u64
        {
            return Ok(MeshFormat::StlBinary);
        }
    }
    if std::str::from_utf8(bytes).is_ok() {
        if contains_ascii_ci(bytes, b"vertex") {
            return Ok(MeshFormat::StlAscii);
        }
        if contains_ascii_ci(bytes, b"\nf ") || contains_ascii_ci(bytes, b"f ") {
            return Ok(MeshFormat::Obj);
        }
    }
    Err(LoadError::Unsupported(
        "format not recognised as STL or OBJ".into(),
    ))
}

fn starts_ascii_ci(hay: &[u8], needle: &[u8]) -> bool {
    hay.len() >= needle.len()
        && hay
            .iter()
            .zip(needle.iter())
            .all(|(a, b)| a.to_ascii_lowercase() == b.to_ascii_lowercase())
}

fn contains_ascii_ci(hay: &[u8], needle: &[u8]) -> bool {
    if needle.len() > hay.len() {
        return false;
    }
    hay.windows(needle.len()).any(|w| {
        w.iter()
            .zip(needle)
            .all(|(a, b)| a.to_ascii_lowercase() == b.to_ascii_lowercase())
    })
}

/// Load a mesh with default limits, auto-detecting STL vs OBJ.
pub fn load_mesh(data: &[u8]) -> Result<(Mesh, MeshFormat), LoadError> {
    load_mesh_with(data, LoadLimits::default())
}

/// Load with explicit limits.
pub fn load_mesh_with(data: &[u8], limits: LoadLimits) -> Result<(Mesh, MeshFormat), LoadError> {
    load_mesh_named("", data, limits)
}

/// Load using a filename hint when present. The hint selects the parser; the
/// content is still validated.
pub fn load_mesh_named(
    name: &str,
    data: &[u8],
    limits: LoadLimits,
) -> Result<(Mesh, MeshFormat), LoadError> {
    if data.len() > limits.max_bytes {
        return Err(LoadError::TooLarge("byte length".into()));
    }
    if data.is_empty() {
        return Err(LoadError::Empty);
    }
    let lower = name.to_ascii_lowercase();
    let format = if lower.ends_with(".obj") {
        MeshFormat::Obj
    } else if lower.ends_with(".stl") {
        let detected = detect_format(data, limits)?;
        if detected == MeshFormat::Obj {
            return Err(LoadError::Malformed("OBJ content in a .stl upload".into()));
        }
        detected
    } else {
        detect_format(data, limits)?
    };
    match format {
        MeshFormat::StlBinary => Ok((load_stl_binary(data, limits)?, format)),
        MeshFormat::StlAscii => Ok((load_stl_ascii(data, limits)?, format)),
        MeshFormat::Obj => Ok((load_obj(data, limits)?, format)),
    }
}

/// Parse a binary STL. The file must be exactly 84 + 50*n bytes or contain
/// trailing data after a complete record set.
pub fn load_stl_binary(data: &[u8], limits: LoadLimits) -> Result<Mesh, LoadError> {
    if data.len() < 84 {
        return err("binary STL shorter than 84 byte header");
    }
    let count = u32::from_le_bytes([data[80], data[81], data[82], data[83]]) as usize;
    if count == 0 {
        return Err(LoadError::Empty);
    }
    if count > limits.max_triangles {
        return Err(LoadError::TooLarge("triangle count".into()));
    }
    let need = 84usize
        .checked_add(
            count
                .checked_mul(50)
                .ok_or_else(|| LoadError::TooLarge("file size".into()))?,
        )
        .ok_or_else(|| LoadError::TooLarge("file size".into()))?;
    if need > data.len() {
        return err(format!(
            "truncated binary STL: {} triangles need {} bytes, got {}",
            count,
            need,
            data.len()
        ));
    }
    let mut builder = MeshBuilder::with_capacity(count / 2 + 3, count);
    for i in 0..count {
        let base = 84 + i * 50;
        // Skip the normal (12 bytes); recompute later from geometry.
        let mut vals = [0.0f64; 9];
        for (k, v) in vals.iter_mut().enumerate() {
            let off = base + 12 + k * 4;
            let f = f32::from_le_bytes([data[off], data[off + 1], data[off + 2], data[off + 3]]);
            if !f.is_finite() {
                return err(format!("non-finite coordinate in triangle {i}"));
            }
            let f = f as f64;
            if f.abs() > MAX_COORD {
                return err(format!("coordinate out of range in triangle {i}"));
            }
            *v = f;
        }
        builder.add_triangle([
            Vec3::new(vals[0], vals[1], vals[2]),
            Vec3::new(vals[3], vals[4], vals[5]),
            Vec3::new(vals[6], vals[7], vals[8]),
        ]);
        if builder.vertex_count() > limits.max_vertices {
            return Err(LoadError::TooLarge("vertex count".into()));
        }
    }
    let mesh = builder.finish();
    if mesh.triangles.is_empty() {
        return Err(LoadError::Empty);
    }
    Ok(mesh)
}

/// Parse an ASCII STL. Supports multiple `solid` blocks and tolerates CRLF,
/// blank lines and keyword case. Rejects unknown keywords and bad structure.
pub fn load_stl_ascii(data: &[u8], limits: LoadLimits) -> Result<Mesh, LoadError> {
    let mut builder = MeshBuilder::new();
    let mut in_facet = false;
    let mut in_loop = false;
    let mut verts: Vec<Vec3> = Vec::with_capacity(3);
    let mut saw_solid = false;
    let mut line_no = 0usize;
    let mut count = 0usize;
    for raw in data.split(|&b| b == b'\n') {
        line_no += 1;
        if raw.len() > limits.max_line_bytes {
            return Err(LoadError::TooLarge("line length".into()));
        }
        let line = std::str::from_utf8(raw)
            .map_err(|_| LoadError::Malformed(format!("non-UTF8 bytes on line {line_no}")))?;
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let mut it = line.split_ascii_whitespace();
        let kw = it.next().unwrap_or("").to_ascii_lowercase();
        match kw.as_str() {
            "solid" => {
                if in_facet || in_loop {
                    return err(format!("solid inside facet on line {line_no}"));
                }
                saw_solid = true;
            }
            "facet" => {
                if in_facet {
                    return err(format!("nested facet on line {line_no}"));
                }
                let normal = it.next();
                if normal.map(|s| s.eq_ignore_ascii_case("normal")) != Some(true) {
                    return err(format!("expected 'normal' on line {line_no}"));
                }
                for _ in 0..3 {
                    let tok = it.next().ok_or_else(|| {
                        LoadError::Malformed(format!("short normal on line {line_no}"))
                    })?;
                    parse_num(tok)?;
                }
                if it.next().is_some() {
                    return err(format!("trailing tokens on line {line_no}"));
                }
                in_facet = true;
                verts.clear();
            }
            "outer" => {
                if !in_facet || in_loop {
                    return err(format!("unexpected 'outer' on line {line_no}"));
                }
                if it.next().map(|s| s.eq_ignore_ascii_case("loop")) != Some(true) {
                    return err(format!("expected 'loop' on line {line_no}"));
                }
                in_loop = true;
            }
            "vertex" => {
                if !in_loop {
                    return err(format!("vertex outside loop on line {line_no}"));
                }
                let x = parse_num(it.next().unwrap_or(""))?;
                let y = parse_num(it.next().unwrap_or(""))?;
                let z = parse_num(it.next().unwrap_or(""))?;
                if it.next().is_some() {
                    return err(format!("trailing tokens on line {line_no}"));
                }
                if verts.len() == 3 {
                    return err(format!("facet with more than 3 vertices on line {line_no}"));
                }
                verts.push(Vec3::new(x, y, z));
            }
            "endloop" => {
                if !in_loop {
                    return err(format!("endloop outside loop on line {line_no}"));
                }
                in_loop = false;
            }
            "endfacet" => {
                if !in_facet || in_loop {
                    return err(format!("unexpected endfacet on line {line_no}"));
                }
                if verts.len() != 3 {
                    return err(format!(
                        "facet with {} vertices on line {line_no}",
                        verts.len()
                    ));
                }
                if builder
                    .add_triangle([verts[0], verts[1], verts[2]])
                    .is_some()
                {
                    count += 1;
                }
                if count > limits.max_triangles {
                    return Err(LoadError::TooLarge("triangle count".into()));
                }
                if builder.vertex_count() > limits.max_vertices {
                    return Err(LoadError::TooLarge("vertex count".into()));
                }
                in_facet = false;
                verts.clear();
            }
            "endsolid" => {
                if in_facet || in_loop {
                    return err(format!("endsolid inside facet on line {line_no}"));
                }
            }
            _ => {
                return err(format!("unknown keyword '{kw}' on line {line_no}"));
            }
        }
    }
    if in_facet || in_loop {
        return err("unterminated facet at end of file");
    }
    if !saw_solid {
        return err("missing solid header");
    }
    let mesh = builder.finish();
    if mesh.triangles.is_empty() {
        return Err(LoadError::Empty);
    }
    Ok(mesh)
}

/// Parse a Wavefront OBJ file.
///
/// Supported: `v`, `f` (polygons are fan triangulated, negative indices
/// allowed), and the ignorable records `vn`, `vt`, `vp`, `o`, `g`, `s`,
/// `usemtl`, `mtllib`, `l`, `p` and comments. Unknown records are rejected so
/// that unsupported surface constructs cannot be silently dropped.
pub fn load_obj(data: &[u8], limits: LoadLimits) -> Result<Mesh, LoadError> {
    let mut positions: Vec<Vec3> = Vec::new();
    let mut builder = MeshBuilder::new();
    let mut line_no = 0usize;
    let mut triangles = 0usize;
    let text = std::str::from_utf8(data)
        .map_err(|_| LoadError::Malformed("OBJ is not valid UTF-8".into()))?;
    for raw in text.split('\n') {
        line_no += 1;
        if raw.len() > limits.max_line_bytes {
            return Err(LoadError::TooLarge("line length".into()));
        }
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = match line.find('#') {
            Some(i) => line[..i].trim(),
            None => line,
        };
        if line.is_empty() {
            continue;
        }
        let mut it = line.split_ascii_whitespace();
        let kw = it.next().unwrap_or("");
        match kw {
            "v" => {
                let x = parse_num(it.next().unwrap_or(""))?;
                let y = parse_num(it.next().unwrap_or(""))?;
                let z = parse_num(it.next().unwrap_or(""))?;
                if let Some(w) = it.next() {
                    let w = parse_num(w)?;
                    if w == 0.0 {
                        return err(format!("zero homogeneous coordinate on line {line_no}"));
                    }
                }
                if it.next().is_some() {
                    return err(format!("too many coordinates on line {line_no}"));
                }
                if positions.len() >= limits.max_vertices {
                    return Err(LoadError::TooLarge("vertex count".into()));
                }
                positions.push(Vec3::new(x, y, z));
            }
            "f" => {
                if positions.is_empty() {
                    return err(format!("face before vertices on line {line_no}"));
                }
                let mut face: Vec<usize> = Vec::new();
                for tok in it {
                    if face.len() >= limits.max_face_vertices {
                        return Err(LoadError::TooLarge("face arity".into()));
                    }
                    let first = tok.split('/').next().unwrap_or("");
                    let idx = parse_index(first, positions.len())?;
                    face.push(idx);
                }
                if face.len() < 3 {
                    return err(format!("face with fewer than 3 vertices on line {line_no}"));
                }
                for w in face.windows(2) {
                    if w[0] == w[1] {
                        return err(format!("repeated vertex in face on line {line_no}"));
                    }
                }
                for i in 1..face.len() - 1 {
                    if face[0] == face[i] || face[0] == face[i + 1] || face[i] == face[i + 1] {
                        continue;
                    }
                    if builder
                        .add_triangle([
                            positions[face[0]],
                            positions[face[i]],
                            positions[face[i + 1]],
                        ])
                        .is_some()
                    {
                        triangles += 1;
                        if triangles > limits.max_triangles {
                            return Err(LoadError::TooLarge("triangle count".into()));
                        }
                    }
                }
            }
            "vn" | "vt" | "vp" => {
                // Texture/vertex-normal data does not affect geometry. Validate
                // only that the record has at least one number so absurd junk
                // is not silently accepted.
                let mut any = false;
                for tok in it {
                    parse_num(tok.split('/').next().unwrap_or(""))?;
                    any = true;
                }
                if !any {
                    return err(format!("empty {kw} record on line {line_no}"));
                }
            }
            "o" | "g" | "s" | "usemtl" | "mtllib" | "l" | "p" => {
                // Names and non-solid primitives are ignored by design.
            }
            _ => {
                return err(format!("unsupported OBJ record '{kw}' on line {line_no}"));
            }
        }
    }
    if builder.vertex_count() > limits.max_vertices {
        return Err(LoadError::TooLarge("vertex count".into()));
    }
    let mesh = builder.finish();
    if mesh.triangles.is_empty() {
        return Err(LoadError::Empty);
    }
    Ok(mesh)
}

/// Encode a mesh as Wavefront OBJ. Vertices use six decimals and faces are
/// one-based triangles. The output is deterministic and round-trips through
/// [`load_obj`].
pub fn encode_obj(mesh: &Mesh) -> String {
    let mut out = String::with_capacity(64 + mesh.vertices.len() * 32 + mesh.triangles.len() * 24);
    out.push_str("# Layer OBJ export\n# units: millimetres\n");
    for v in &mesh.vertices {
        out.push_str(&format!("v {:.6} {:.6} {:.6}\n", v.x, v.y, v.z));
    }
    for t in &mesh.triangles {
        out.push_str(&format!("f {} {} {}\n", t[0] + 1, t[1] + 1, t[2] + 1));
    }
    out
}

/// Encode a mesh as binary STL (used by exports and tests). Normals are
/// recomputed from geometry; degenerate faces get a zero normal.
pub fn encode_stl_binary(mesh: &Mesh) -> Vec<u8> {
    let mut out = Vec::with_capacity(84 + mesh.triangles.len() * 50);
    let mut header = [0u8; 80];
    let tag = b"Layer binary STL";
    header[..tag.len()].copy_from_slice(tag);
    out.extend_from_slice(&header);
    out.extend_from_slice(&(mesh.triangles.len() as u32).to_le_bytes());
    for i in 0..mesh.triangles.len() {
        let t = mesh.triangle(i).unwrap_or([
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 0.0),
        ]);
        let n = mesh.face_normal(i).unwrap_or(Vec3::ZERO);
        for v in [n, t[0], t[1], t[2]] {
            out.extend_from_slice(&(v.x as f32).to_le_bytes());
            out.extend_from_slice(&(v.y as f32).to_le_bytes());
            out.extend_from_slice(&(v.z as f32).to_le_bytes());
        }
        out.extend_from_slice(&[0, 0]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube_obj() -> String {
        let mut s = String::from("# unit cube\n");
        for v in [
            [0, 0, 0],
            [10, 0, 0],
            [10, 10, 0],
            [0, 10, 0],
            [0, 0, 10],
            [10, 0, 10],
            [10, 10, 10],
            [0, 10, 10],
        ] {
            s.push_str(&format!("v {} {} {}\n", v[0], v[1], v[2]));
        }
        s.push_str("f 1 3 2\nf 1 4 3\nf 5 6 7\nf 5 7 8\n");
        s.push_str("f 1 2 6\nf 1 6 5\nf 2 3 7\nf 2 7 6\n");
        s.push_str("f 3 4 8\nf 3 8 7\nf 4 1 5\nf 4 5 8\n");
        s
    }

    fn cube_ascii_stl() -> String {
        let cube = Mesh::cube(10.0);
        let mut s = String::from("solid cube\n");
        for i in 0..cube.triangles.len() {
            let t = cube.triangle(i).unwrap();
            let n = cube.face_normal(i).unwrap();
            s.push_str(&format!(
                "  facet normal {} {} {}\n    outer loop\n",
                n.x, n.y, n.z
            ));
            for v in t {
                s.push_str(&format!("      vertex {} {} {}\n", v.x, v.y, v.z));
            }
            s.push_str("    endloop\n  endfacet\n");
        }
        s.push_str("endsolid cube\n");
        s
    }

    #[test]
    fn detects_binary_and_ascii() {
        let cube = Mesh::cube(10.0);
        let bin = encode_stl_binary(&cube);
        assert_eq!(
            detect_format(&bin, LoadLimits::default()).unwrap(),
            MeshFormat::StlBinary
        );
        let ascii = cube_ascii_stl();
        assert_eq!(
            detect_format(ascii.as_bytes(), LoadLimits::default()).unwrap(),
            MeshFormat::StlAscii
        );
        assert_eq!(
            detect_format(cube_obj().as_bytes(), LoadLimits::default()).unwrap(),
            MeshFormat::Obj
        );
    }

    #[test]
    fn binary_roundtrip() {
        let cube = Mesh::cube(10.0);
        let bytes = encode_stl_binary(&cube);
        let (m, fmt) = load_mesh(&bytes).unwrap();
        assert_eq!(fmt, MeshFormat::StlBinary);
        assert_eq!(m.triangle_count(), 12);
        assert_eq!(m.vertex_count(), 8);
        assert!((m.volume() - 1000.0).abs() < 1e-6);
        assert!(m.is_watertight());
    }

    #[test]
    fn ascii_roundtrip() {
        let text = cube_ascii_stl();
        let (m, fmt) = load_mesh(text.as_bytes()).unwrap();
        assert_eq!(fmt, MeshFormat::StlAscii);
        assert_eq!(m.triangle_count(), 12);
        assert!((m.volume() - 1000.0).abs() < 1e-6);
    }

    #[test]
    fn ascii_accepts_crlf_and_case() {
        let text = cube_ascii_stl().replace('\n', "\r\n").to_uppercase();
        // Uppercasing changes the solid name too, which is fine.
        let m = load_stl_ascii(text.as_bytes(), LoadLimits::default()).unwrap();
        assert_eq!(m.triangle_count(), 12);
    }

    #[test]
    fn obj_roundtrip() {
        let (m, fmt) = load_mesh(cube_obj().as_bytes()).unwrap();
        assert_eq!(fmt, MeshFormat::Obj);
        assert_eq!(m.triangle_count(), 12);
        assert!((m.volume() - 1000.0).abs() < 1e-6);
        assert!(m.is_watertight());
    }

    #[test]
    fn obj_negative_indices_and_polygons() {
        let text = "v 0 0 0\nv 10 0 0\nv 10 10 0\nv 0 10 0\nf -4 -3 -2 -1\n";
        let m = load_obj(text.as_bytes(), LoadLimits::default()).unwrap();
        assert_eq!(m.triangle_count(), 2);
        assert!((m.surface_area() - 100.0).abs() < 1e-9);
    }

    #[test]
    fn obj_face_attributes_are_accepted() {
        let text = "v 0 0 0\nv 1 0 0\nv 0 1 0\nvt 0 0\nvn 0 0 1\nf 1/1/1 2/1/1 3/1/1\n";
        let m = load_obj(text.as_bytes(), LoadLimits::default()).unwrap();
        assert_eq!(m.triangle_count(), 1);
    }

    #[test]
    fn rejects_truncated_binary() {
        let cube = Mesh::cube(4.0);
        let mut bytes = encode_stl_binary(&cube);
        bytes.truncate(bytes.len() - 5);
        assert!(load_stl_binary(&bytes, LoadLimits::default()).is_err());
    }

    #[test]
    fn rejects_zero_and_huge_counts() {
        let mut header = vec![0u8; 84];
        header[0] = b'x';
        assert_eq!(
            load_stl_binary(&header, LoadLimits::default()).unwrap_err(),
            LoadError::Empty
        );
        let mut header = vec![0u8; 84];
        header[80..84].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(matches!(
            load_stl_binary(&header, LoadLimits::default()),
            Err(LoadError::TooLarge(_))
        ));
    }

    #[test]
    fn rejects_non_finite_binary() {
        let cube = Mesh::cube(1.0);
        let mut bytes = encode_stl_binary(&cube);
        bytes[96..100].copy_from_slice(&f32::NAN.to_le_bytes());
        assert!(load_stl_binary(&bytes, LoadLimits::default()).is_err());
        let mut bytes = encode_stl_binary(&cube);
        bytes[96..100].copy_from_slice(&f32::INFINITY.to_le_bytes());
        assert!(load_stl_binary(&bytes, LoadLimits::default()).is_err());
    }

    #[test]
    fn rejects_malformed_ascii() {
        let cases = [
            "solid\nendsolid\n",
            "solid x\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nendloop\nendfacet\nendsolid\n",
            "solid x\nfacet normal nan 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\nendloop\nendfacet\nendsolid\n",
            "solid x\ngarbage\nendsolid\n",
            "solid x\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\nvertex 0 0 1\nendloop\nendfacet\nendsolid\n",
        ];
        for c in cases {
            assert!(
                load_stl_ascii(c.as_bytes(), LoadLimits::default()).is_err(),
                "{c:?}"
            );
        }
    }

    #[test]
    fn rejects_malformed_obj() {
        let cases = [
            "",
            "v 0 0 0\n",
            "f 1 2 3\n",
            "v 0 0 0\nf 1 2 3\n",
            "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 0 1 2\n",
            "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 9\n",
            "v nan 0 0\n",
            "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 1 2\n",
            "v 0 0 0\nsurf 1\n",
            "v 1e99 0 0\n",
        ];
        for c in cases {
            assert!(
                load_obj(c.as_bytes(), LoadLimits::default()).is_err(),
                "{c:?}"
            );
        }
    }

    #[test]
    fn limit_checks() {
        let cube = Mesh::cube(1.0);
        let bytes = encode_stl_binary(&cube);
        let limits = LoadLimits {
            max_triangles: 2,
            ..Default::default()
        };
        assert!(matches!(
            load_stl_binary(&bytes, limits),
            Err(LoadError::TooLarge(_))
        ));
        let limits = LoadLimits {
            max_bytes: 10,
            ..Default::default()
        };
        assert!(matches!(
            load_mesh_with(&bytes, limits),
            Err(LoadError::TooLarge(_))
        ));
    }

    #[test]
    fn binary_with_solid_header_is_detected_as_binary() {
        let mut bytes = encode_stl_binary(&Mesh::cube(2.0));
        bytes[..5].copy_from_slice(b"solid");
        assert_eq!(
            detect_format(&bytes, LoadLimits::default()).unwrap(),
            MeshFormat::StlBinary
        );
    }

    #[test]
    fn name_hint_is_respected() {
        let bytes = cube_obj().into_bytes();
        let (_, fmt) = load_mesh_named("part.obj", &bytes, LoadLimits::default()).unwrap();
        assert_eq!(fmt, MeshFormat::Obj);
        let stl = encode_stl_binary(&Mesh::cube(2.0));
        assert!(load_mesh_named("part.obj", &stl, LoadLimits::default()).is_err());
    }

    #[test]
    fn empty_and_unknown() {
        assert_eq!(load_mesh(b"").unwrap_err(), LoadError::Empty);
        assert!(load_mesh(&[1, 2, 3, 4, 5, 6]).is_err());
    }

    #[test]
    fn obj_encoder_round_trips() {
        for mesh in [
            Mesh::cube(10.0),
            Mesh::cylinder(5.0, 12.0, 16),
            Mesh::sphere(8.0, 8, 12),
        ] {
            let text = encode_obj(&mesh);
            assert!(text.starts_with("# Layer OBJ export"));
            assert!(text.contains("\nf 1 "));
            let (loaded, fmt) =
                load_mesh_named("export.obj", text.as_bytes(), LoadLimits::default()).unwrap();
            assert_eq!(fmt, MeshFormat::Obj);
            assert_eq!(loaded.triangles.len(), mesh.triangles.len());
            assert!(loaded.is_watertight());
            assert!(((loaded.volume() - mesh.volume()) / mesh.volume().max(1e-9)).abs() < 1e-4);
        }
    }

    #[test]
    fn obj_encoder_is_stable() {
        let mesh = Mesh::torus(10.0, 3.0, 16, 8);
        assert_eq!(encode_obj(&mesh), encode_obj(&mesh));
    }
}
