//! Mesh I/O properties: every supported fixture must survive binary STL, ASCII
//! STL and OBJ round-trips with topology and volume intact. Limits and name
//! hints must fail safely.

use layer::geom::vec::Vec3;
use layer::mesh::{
    encode_obj, encode_stl_binary, load_mesh, load_mesh_named, load_obj, load_stl_ascii, LoadError,
    LoadLimits, Mesh, MeshFormat,
};

fn fixtures() -> Vec<(&'static str, Mesh)> {
    vec![
        ("cube", Mesh::cube(12.0)),
        (
            "box",
            Mesh::box_mesh(Vec3::new(-4.0, -2.0, 0.0), Vec3::new(8.0, 10.0, 6.0)),
        ),
        ("cylinder", Mesh::cylinder(6.0, 15.0, 24)),
        ("sphere", Mesh::sphere(9.0, 12, 20)),
        ("torus", Mesh::torus(12.0, 3.0, 24, 12)),
        ("pyramid", Mesh::pyramid(14.0, 20.0)),
    ]
}

fn ascii_stl(mesh: &Mesh) -> String {
    let mut s = String::from("solid layer\n");
    for i in 0..mesh.triangles.len() {
        let t = mesh.triangle(i).unwrap();
        let n = mesh.face_normal(i).unwrap_or(Vec3::ZERO);
        s.push_str(&format!(
            "facet normal {:.9} {:.9} {:.9}\nouter loop\n",
            n.x, n.y, n.z
        ));
        for v in t {
            s.push_str(&format!("vertex {:.9} {:.9} {:.9}\n", v.x, v.y, v.z));
        }
        s.push_str("endloop\nendfacet\n");
    }
    s.push_str("endsolid layer\n");
    s
}

#[test]
fn all_formats_round_trip_fixtures() {
    for (name, mesh) in fixtures() {
        let volume = mesh.volume();
        let binary = encode_stl_binary(&mesh);
        let (m, fmt) = load_mesh(&binary).unwrap();
        assert_eq!(fmt, MeshFormat::StlBinary, "{name}");
        assert_eq!(m.triangles.len(), mesh.triangles.len(), "{name}");
        assert!(m.is_watertight(), "{name}");
        assert!((m.volume() - volume).abs() / volume < 1e-4, "{name}");

        let ascii = ascii_stl(&mesh);
        let (m, fmt) =
            load_mesh_named("part.stl", ascii.as_bytes(), LoadLimits::default()).unwrap();
        assert_eq!(fmt, MeshFormat::StlAscii, "{name}");
        assert!(m.is_watertight(), "{name}");
        assert!((m.volume() - volume).abs() / volume < 1e-5, "{name}");

        let obj = encode_obj(&mesh);
        let (m, fmt) = load_mesh_named("part.obj", obj.as_bytes(), LoadLimits::default()).unwrap();
        assert_eq!(fmt, MeshFormat::Obj, "{name}");
        assert!(m.is_watertight(), "{name}");
        assert!((m.volume() - volume).abs() / volume < 1e-4, "{name}");
    }
}

#[test]
fn limits_and_name_hints_fail_cleanly() {
    let cube = Mesh::cube(10.0);
    let binary = encode_stl_binary(&cube);
    let limits = LoadLimits {
        max_triangles: 4,
        ..Default::default()
    };
    assert!(matches!(
        load_mesh_named("x.stl", &binary, limits),
        Err(LoadError::TooLarge(_))
    ));
    let limits = LoadLimits {
        max_bytes: 20,
        ..Default::default()
    };
    assert!(matches!(
        load_mesh_named("x.stl", &binary, limits),
        Err(LoadError::TooLarge(_))
    ));
    // OBJ content with a .stl hint is rejected.
    let obj = encode_obj(&cube);
    assert!(load_mesh_named("x.stl", obj.as_bytes(), LoadLimits::default()).is_err());
    // Empty and random binary.
    assert_eq!(
        load_mesh_named("x.stl", b"", LoadLimits::default()).unwrap_err(),
        LoadError::Empty
    );
    assert!(load_mesh_named("x.bin", &[0u8; 100], LoadLimits::default()).is_err());
}

#[test]
fn ascii_structure_is_validated() {
    let cases = [
        "solid x\n",
        "solid x\nendsolid\n",
        "solid x\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nendloop\nendfacet\nendsolid\n",
        "solid x\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\nvertex 0 0 1\nendloop\nendfacet\nendsolid\n",
        "solid x\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\nendloop\nendsolid\n",
        "solid x\nfacet normal 0 0 nan\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\nendloop\nendfacet\nendsolid\n",
        "solid x\nbogus\nendsolid\n",
    ];
    for c in cases {
        assert!(
            load_stl_ascii(c.as_bytes(), LoadLimits::default()).is_err(),
            "{c:?} was accepted"
        );
    }
}

#[test]
fn obj_structure_is_validated() {
    let cases = [
        "v 0 0 0\n",
        "f 1 2 3\n",
        "v 0 0 0\nf 1 2 3\n",
        "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 0 1 2\n",
        "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 4\n",
        "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 1 2\n",
        "v nan 0 0\n",
        "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2\n",
        "v 0 0 0\nsurface 1\n",
    ];
    for c in cases {
        assert!(
            load_obj(c.as_bytes(), LoadLimits::default()).is_err(),
            "{c:?} was accepted"
        );
    }
}

#[test]
fn binary_stl_truncation_and_bad_count_are_errors() {
    let cube = Mesh::cube(5.0);
    let bytes = encode_stl_binary(&cube);
    for cut in [0, 20, 83, 84, bytes.len() - 1] {
        if cut < bytes.len() {
            assert!(
                layer::mesh::load_stl_binary(&bytes[..cut], LoadLimits::default()).is_err(),
                "truncated at {cut} was accepted"
            );
        }
    }
    let mut bad = bytes.clone();
    bad[80..84].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(matches!(
        layer::mesh::load_stl_binary(&bad, LoadLimits::default()),
        Err(LoadError::TooLarge(_))
    ));
}
