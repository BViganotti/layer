//! The checked-in examples must stay loadable, watertight and parseable. This
//! also pins the example G-code hash so an accidental pipeline change is
//! noticed during review.

use layer::gcode::parser::parse_gcode;
use layer::gcode::profile::PrinterProfile;
use layer::gcode::sim::{simulate, SimOptions};
use layer::geom::fnv1a;
use layer::mesh::load_mesh_named;
use layer::slice::plane::slice_uniform;
use std::path::PathBuf;

fn examples_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("examples")
}

#[test]
fn checked_in_meshes_load_and_slice() {
    let dir = examples_dir();
    let cases = [
        ("stl/cube-20mm.stl", 12),
        ("stl/bracket-30mm.stl", 24),
        ("stl/knob-30mm.stl", 864),
        ("stl/sphere-30mm.stl", 1472),
        ("stl/torus-36mm.stl", 1024),
        ("obj/cube-20mm.obj", 12),
    ];
    for (name, expected_triangles) in cases {
        let bytes = std::fs::read(dir.join(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
        let (mesh, format) = load_mesh_named(name, &bytes, Default::default())
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(mesh.triangles.len(), expected_triangles, "{name}");
        assert!(mesh.is_watertight(), "{name} is not watertight");
        assert!(mesh.is_manifold(), "{name} is not manifold");
        assert!(mesh.volume() > 1.0, "{name} has no volume");
        let model = slice_uniform(&mesh, 0.5).unwrap();
        assert!(model.layer_count() > 0, "{name}");
        assert_eq!(model.open_chains, 0, "{name}");
        for layer in &model.layers {
            for c in &layer.contours {
                assert!(
                    layer_geom_self_intersections(&c.points) == 0,
                    "{name}: layer {} self-intersects",
                    layer.index
                );
            }
        }
        eprintln!("{name}: {format}, {} layers", model.layer_count());
    }
}

fn layer_geom_self_intersections(points: &[layer::geom::vec::Vec2]) -> usize {
    layer::geom::poly::count_self_intersections(points, 1)
}

#[test]
fn example_gcode_round_trips_and_hash_is_stable() {
    let bytes = std::fs::read(examples_dir().join("gcode/cube-20mm.gcode")).unwrap();
    let hash = fnv1a(&bytes);
    assert_eq!(
        hash, 0xacd7_6318_62cb_10a9,
        "example G-code changed; regenerate examples and update docs"
    );
    let text = std::str::from_utf8(&bytes).unwrap();
    let program = parse_gcode(text).unwrap();
    assert_eq!(program.layer_heights.len(), 50);
    assert!(program.moves.len() > 1000);
    assert!(program.extruded_length > 100.0);
    assert_eq!(program.warnings.len(), 0);
    let sim = simulate(&program, SimOptions::for_printer(PrinterProfile::ENDER3));
    assert!(sim.total_time_s > 300.0);
    assert!(sim.total_time_s < 100_000.0);
    assert_eq!(sim.out_of_bounds, 0);
    assert!(sim.within_bounds(PrinterProfile::ENDER3));
    assert!(program.max_nozzle_temp >= 200.0);
}

#[test]
fn profiles_json_is_valid_and_matches_the_code() {
    use layer::studio::json;
    let text = std::fs::read_to_string(examples_dir().join("profiles.json")).unwrap();
    let value = json::parse(&text).unwrap();
    let printers = value.get("printers").and_then(|v| v.as_array()).unwrap();
    assert_eq!(printers.len(), 5);
    let materials = value.get("materials").and_then(|v| v.as_array()).unwrap();
    assert_eq!(materials.len(), 3);
    for p in printers {
        let id = p.get("id").and_then(|v| v.as_str()).unwrap();
        let profile = PrinterProfile::get(id).expect("profile in code");
        let build = p.get("build").and_then(|v| v.as_array()).unwrap();
        assert!((build[0].as_f64().unwrap() - profile.build_x).abs() < 1e-9);
        assert_eq!(
            p.get("nozzle").and_then(|v| v.as_f64()),
            Some(profile.nozzle_diameter)
        );
    }
}
