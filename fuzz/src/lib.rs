//! Deterministic malformed-input corpus for Layer's loaders and parser.
//!
//! The harness is intentionally dependency free. It generates explicit invalid
//! STL/OBJ/G-code cases plus random mutations of valid fixtures, runs each in
//! `catch_unwind`, and reports clean failures. It is used by both the `layer-fuzz`
//! binary and the integration tests.

use layer_gcode::parse_gcode;
use layer_geom::Rng;
use layer_mesh::{encode_stl_binary, load_mesh_named, LoadLimits, Mesh, MeshFormat};

/// Aggregate result of a fuzz run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FuzzStats {
    pub total: usize,
    pub mesh_cases: usize,
    pub gcode_cases: usize,
    pub json_cases: usize,
    pub error_cases: usize,
    pub accepted_cases: usize,
    pub panics: usize,
    pub seed: u64,
}

const LIMITS: LoadLimits = LoadLimits {
    max_triangles: 100_000,
    max_vertices: 300_000,
    max_bytes: 4 * 1024 * 1024,
    max_line_bytes: 16 * 1024,
    max_face_vertices: 512,
};

fn mutate(rng: &mut Rng, data: &[u8]) -> Vec<u8> {
    let mut out = data.to_vec();
    if out.is_empty() {
        return out;
    }
    let edits = 1 + rng.below(6) as usize;
    for _ in 0..edits {
        if out.is_empty() {
            break;
        }
        let choice = rng.below(4);
        let pos = rng.below(out.len() as u32) as usize;
        match choice {
            0 => out[pos] = rng.next_u32() as u8,
            1 => out.truncate(pos),
            2 => out.insert(pos, rng.next_u32() as u8),
            _ => {
                let len = (rng.below(16) + 1) as usize;
                for _ in 0..len {
                    out.insert(pos, rng.next_u32() as u8);
                }
            }
        }
        if out.len() > 2 * 1024 * 1024 {
            out.truncate(2 * 1024 * 1024);
        }
    }
    out
}

fn invalid_ascii_stl(rng: &mut Rng) -> String {
    let templates = [
        "solid\nendsolid\n",
        "solid x\nfacet normal nan 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\nendloop\nendfacet\nendsolid\n",
        "solid x\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nendloop\nendfacet\nendsolid\n",
        "solid x\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\nvertex 9 9 9\nendloop\nendfacet\nendsolid\n",
        "solid x\ngarbage keyword here\nendsolid\n",
        "solid x\nfacet normal 0 0 1\nvertex 0 0 0\n",
        "not even stl\n",
        "solid x\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\nendloop\n",
    ];
    templates[rng.below(templates.len() as u32) as usize].to_string()
}

fn invalid_obj(rng: &mut Rng) -> String {
    let templates = [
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
        "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1/2/3 4/5/6\n",
    ];
    templates[rng.below(templates.len() as u32) as usize].to_string()
}

fn invalid_gcode(rng: &mut Rng) -> String {
    let templates = [
        "G1 Xnan\n",
        "G1 X1e999\n",
        "G1 X\n",
        "G1 X1 (unterminated\n",
        "G2 X10 Y10 I5 J0\n",
        "G1 X1 Y2 E\n",
        "G1 X1 Y2 E-1 F0\n",
        "G1 X1 Y2 Z\n",
        "G92 X\n",
        "G28 X Y Z Q\n",
        "G1 X1 Y2 E1*ZZ\n",
        "M104 S-999\n",
        "G1 X1 Y2 E1 F-1\n",
        "G1 X99999999999999999999999999999999 Y1\n",
        "G1 X1 Y2 E1\x00\n",
        "G1 X1 Y2 E1\nG1 X2 (bad\n",
        "\u{0000}\u{0001}\u{0002}\u{0003}",
    ];
    templates[rng.below(templates.len() as u32) as usize].to_string()
}

/// Run `count` cases with a deterministic seed.
pub fn run(seed: u64, count: usize) -> FuzzStats {
    let mut stats = FuzzStats {
        seed,
        ..Default::default()
    };
    let mut rng = Rng::new(seed.max(1));
    let cube = Mesh::cube(10.0);
    let binary = encode_stl_binary(&cube);
    let ascii = {
        let mut s = String::from("solid cube\n");
        for i in 0..cube.triangles.len() {
            let t = cube.triangle(i).unwrap();
            let n = cube.face_normal(i).unwrap();
            s.push_str(&format!(
                "facet normal {} {} {}\nouter loop\n",
                n.x, n.y, n.z
            ));
            for v in t {
                s.push_str(&format!("vertex {} {} {}\n", v.x, v.y, v.z));
            }
            s.push_str("endloop\nendfacet\n");
        }
        s.push_str("endsolid cube\n");
        s
    };
    let obj = {
        let mut s = String::new();
        for v in &cube.vertices {
            s.push_str(&format!("v {} {} {}\n", v.x, v.y, v.z));
        }
        for t in &cube.triangles {
            s.push_str(&format!("f {} {} {}\n", t[0] + 1, t[1] + 1, t[2] + 1));
        }
        s
    };
    let base_gcode = "G21\nG90\nM83\nG1 X10 Y10 E1 F600\nG1 X20 Y10 E2 F600\nG1 X20 Y20 E3 F600\nG1 E-1 F1200\nG1 E1\n";
    for i in 0..count {
        let category = i % 10;
        stats.total += 1;
        let outcome = match category {
            0 => {
                stats.mesh_cases += 1;
                let mut bad = binary.clone();
                bad.truncate((rng.below(bad.len() as u32) + 1) as usize);
                std::panic::catch_unwind(|| load_mesh_named("bad.stl", &bad, LIMITS).is_ok())
            }
            1 => {
                stats.mesh_cases += 1;
                let mut bad = binary.clone();
                if bad.len() >= 88 {
                    let pos = 84 + rng.below((bad.len() - 88) as u32) as usize;
                    bad[pos..pos + 4].copy_from_slice(&f32::NAN.to_le_bytes());
                }
                std::panic::catch_unwind(|| load_mesh_named("bad.stl", &bad, LIMITS).is_ok())
            }
            2 => {
                stats.mesh_cases += 1;
                let text = invalid_ascii_stl(&mut rng);
                std::panic::catch_unwind(|| {
                    load_mesh_named("bad.stl", text.as_bytes(), LIMITS).is_ok()
                })
            }
            3 => {
                stats.mesh_cases += 1;
                let text = invalid_obj(&mut rng);
                std::panic::catch_unwind(|| {
                    load_mesh_named("bad.obj", text.as_bytes(), LIMITS).is_ok()
                })
            }
            4 => {
                stats.mesh_cases += 1;
                let len = rng.below(2048) as usize;
                let mut bytes = vec![0u8; len];
                for b in &mut bytes {
                    *b = rng.next_u32() as u8;
                }
                std::panic::catch_unwind(|| load_mesh_named("random.bin", &bytes, LIMITS).is_ok())
            }
            5 => {
                stats.mesh_cases += 1;
                let mut bytes = match rng.below(2) {
                    0 => ascii.as_bytes().to_vec(),
                    _ => obj.as_bytes().to_vec(),
                };
                bytes = mutate(&mut rng, &bytes);
                let name = if rng.below(2) == 0 { "m.stl" } else { "m.obj" };
                std::panic::catch_unwind(|| load_mesh_named(name, &bytes, LIMITS).is_ok())
            }
            6 => {
                stats.gcode_cases += 1;
                let text = invalid_gcode(&mut rng);
                std::panic::catch_unwind(|| parse_gcode(&text).is_ok())
            }
            7 => {
                stats.gcode_cases += 1;
                let mut bytes = base_gcode.as_bytes().to_vec();
                bytes = mutate(&mut rng, &bytes);
                let text = String::from_utf8_lossy(&bytes).to_string();
                std::panic::catch_unwind(|| parse_gcode(&text).is_ok())
            }
            8 => {
                stats.gcode_cases += 1;
                let len = rng.below(1024) as usize;
                let mut text = String::with_capacity(len);
                for _ in 0..len {
                    let b = 0x20 + rng.below(95) as u8;
                    text.push(b as char);
                }
                std::panic::catch_unwind(|| parse_gcode(&text).is_ok())
            }
            _ => {
                stats.mesh_cases += 1;
                // A deliberately huge line must fail without allocating the
                // whole input from a parsed string.
                let mut text = String::from("solid x\n");
                text.push_str(&"vertex 0 0 0 ".repeat(2000));
                text.push('\n');
                std::panic::catch_unwind(|| {
                    load_mesh_named("huge.stl", text.as_bytes(), LIMITS).is_ok()
                })
            }
        };
        match outcome {
            Ok(true) => stats.accepted_cases += 1,
            Ok(false) => stats.error_cases += 1,
            Err(_) => stats.panics += 1,
        }
    }
    stats
}

/// Malformed JSON/settings corpus. The Studio must reject bad request bodies
/// without panicking; unknown-but-valid JSON is accepted by the settings layer.
pub fn run_json(seed: u64, count: usize) -> FuzzStats {
    use layer_studio::json::{parse_with, Limits};
    let mut stats = FuzzStats {
        seed,
        ..Default::default()
    };
    let mut rng = Rng::new(seed.max(1));
    let valid =
        r#"{"layerHeight":0.2,"wallCount":2,"infillPattern":"lines","supportEnabled":false}"#;
    for i in 0..count {
        stats.total += 1;
        stats.json_cases += 1;
        let text = match i % 8 {
            0 => {
                let mut s = valid.to_string();
                let cut = rng.below(valid.len() as u32) as usize;
                s.truncate(cut);
                s
            }
            1 => format!("{{\"layerHeight\":{}}}", "9".repeat(400)),
            2 => "{\"a\":1,\"a\":2}".to_string(),
            3 => format!("{}{}", "[".repeat(40), "]".repeat(40)),
            4 => "{\"s\":\"\\x\"}".to_string(),
            5 => "{\"n\":NaN}".to_string(),
            6 => "{\"n\":1e999}".to_string(),
            _ => {
                let len = rng.below(512) as usize;
                let mut s = String::with_capacity(len);
                for _ in 0..len {
                    s.push((rng.below(128) as u8) as char);
                }
                s
            }
        };
        let out = std::panic::catch_unwind(|| {
            let limits = Limits {
                max_input: 4096,
                max_string: 256,
                max_depth: 16,
                ..Default::default()
            };
            parse_with(&text, limits).is_ok()
        });
        match out {
            Ok(true) => stats.accepted_cases += 1,
            Ok(false) => stats.error_cases += 1,
            Err(_) => stats.panics += 1,
        }
    }
    stats
}

/// Build a valid binary STL that callers can use as a mutation seed.
pub fn valid_stl() -> Vec<u8> {
    encode_stl_binary(&Mesh::cube(10.0))
}

/// Format marker used in case names; kept small and deterministic.
pub fn format_name(f: MeshFormat) -> &'static str {
    f.name()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_corpus_has_no_panics() {
        let stats = run(7, 200);
        assert_eq!(stats.total, 200);
        assert_eq!(stats.panics, 0);
        assert!(stats.error_cases > 150, "{stats:?}");
    }

    #[test]
    fn mutation_is_bounded() {
        let mut rng = Rng::new(3);
        let seed = valid_stl();
        for _ in 0..100 {
            let m = mutate(&mut rng, &seed);
            assert!(m.len() <= 2 * 1024 * 1024);
        }
    }
}
