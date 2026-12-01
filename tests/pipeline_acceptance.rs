//! End-to-end acceptance checks for volume, G-code bounds, supports and
//! determinism. These use only internal invariants and the repo's own parser.

use layer::engine::{run_job, SliceSettings};
use layer::gcode::parser::{parse_gcode, MoveKind};
use layer::gcode::profile::PrinterProfile;
use layer::geom::vec::Vec3;
use layer::mesh::shapes::demo_bracket;
use layer::mesh::Mesh;

fn solid_settings() -> SliceSettings {
    let mut s = SliceSettings::default();
    s.layer_height = 0.2;
    s.first_layer_height = 0.2;
    s.wall_count = 0;
    s.top_layers = 0;
    s.bottom_layers = 0;
    s.infill_density = 1.0;
    s.skirt_loops = 0;
    s.support_enabled = false;
    s
}

#[test]
fn solid_infill_volume_is_conserved_within_point_one_percent() {
    let fixtures = vec![
        ("cube", Mesh::cube(20.0)),
        (
            "box",
            Mesh::box_mesh(Vec3::new(0.0, 0.0, 0.0), Vec3::new(24.0, 12.0, 8.0)),
        ),
        ("cylinder", Mesh::cylinder(10.0, 15.0, 48)),
    ];
    for (name, mesh) in fixtures {
        let mesh_volume = mesh.volume();
        let job = run_job(mesh, solid_settings()).unwrap();
        let err_mesh = (job.analysis.extrusion_volume - mesh_volume).abs() / mesh_volume * 100.0;
        let err_slice = (job.analysis.slice_volume - mesh_volume).abs() / mesh_volume * 100.0;
        let err_gcode = (job.analysis.filament_length * job.settings.printer.filament_area()
            - mesh_volume)
            .abs()
            / mesh_volume
            * 100.0;
        assert!(
            err_mesh < 0.1,
            "{name}: extrusion volume error {err_mesh:.4}%"
        );
        assert!(
            err_slice < 0.1,
            "{name}: slice volume error {err_slice:.4}%"
        );
        assert!(
            err_gcode < 0.1,
            "{name}: parsed G-code volume error {err_gcode:.4}%"
        );
        assert_eq!(job.analysis.out_of_bounds, 0, "{name}");
        assert!(job.analysis.extrusion_error_pct < 0.1, "{name}");
    }
}

#[test]
fn extrusions_stay_inside_model_bounds_after_round_trip() {
    let fixtures = vec![
        ("cube", Mesh::cube(18.0)),
        ("cylinder", Mesh::cylinder(8.0, 14.0, 40)),
        ("torus", Mesh::torus(12.0, 3.0, 36, 18)),
    ];
    for (name, mesh) in fixtures {
        let mut s = SliceSettings::default();
        s.layer_height = 0.35;
        s.first_layer_height = 0.35;
        s.wall_count = 2;
        s.infill_density = 0.25;
        s.infill_pattern = layer::fill::infill::InfillPattern::Grid;
        s.skirt_loops = 0;
        s.brim_width = 0.0;
        s.support_enabled = false;
        let job = run_job(mesh, s).unwrap();
        let mb = job.mesh_stats.bounds;
        let pad = job.settings.effective_line_width() + 0.05;
        let program = parse_gcode(&job.gcode).unwrap();
        assert!(program.moves.len() > 100);
        let mut extrudes = 0usize;
        for mv in &program.moves {
            if mv.kind != MoveKind::Extrude {
                continue;
            }
            extrudes += 1;
            for p in [mv.start, mv.end] {
                assert!(
                    p.x >= mb.min.x - pad
                        && p.x <= mb.max.x + pad
                        && p.y >= mb.min.y - pad
                        && p.y <= mb.max.y + pad,
                    "{name}: extrusion at {p:?} outside {:?}",
                    mb
                );
                assert!(
                    p.z >= -1e-6 && p.z <= job.analysis.height_mm + 0.01,
                    "{name}: Z {p:?} outside model height {}",
                    job.analysis.height_mm
                );
            }
        }
        assert!(extrudes > 0);
        assert_eq!(job.simulation.out_of_bounds, 0, "{name}");
        let b = job.analysis.bounds;
        assert!(b.min.x >= mb.min.x - pad, "{name}");
        assert!(b.max.x <= mb.max.x + pad, "{name}");
        assert!(b.max.z <= job.analysis.height_mm + 0.01, "{name}");
    }
}

fn stilt_bridge() -> Mesh {
    let mut mesh = Mesh::default();
    let parts = [
        Mesh::box_mesh(Vec3::new(0.0, 0.0, 0.0), Vec3::new(4.0, 12.0, 10.0)),
        Mesh::box_mesh(Vec3::new(16.0, 0.0, 0.0), Vec3::new(20.0, 12.0, 10.0)),
        Mesh::box_mesh(Vec3::new(0.0, 0.0, 10.0), Vec3::new(20.0, 12.0, 13.0)),
    ];
    for p in parts {
        let base = mesh.vertices.len() as u32;
        mesh.vertices.extend_from_slice(&p.vertices);
        for t in &p.triangles {
            mesh.triangles.push([t[0] + base, t[1] + base, t[2] + base]);
        }
    }
    mesh
}

#[test]
fn supports_are_only_under_overhangs_and_clipped_by_the_part() {
    let mesh = demo_bracket(30.0, 20.0, 30.0, 8.0);
    let mut s = SliceSettings::default();
    s.layer_height = 0.4;
    s.first_layer_height = 0.4;
    s.wall_count = 1;
    s.infill_density = 0.15;
    s.support_enabled = true;
    s.support_angle_deg = 55.0;
    s.skirt_loops = 0;
    let job = run_job(mesh, s).unwrap();
    assert!(job.analysis.support_length > 0.0);
    assert!(!job.supports.facets.is_empty());
    let margin = job.settings.support_margin + job.settings.effective_line_width();
    for layer in &job.supports.layers {
        if layer.paths.is_empty() {
            continue;
        }
        for path in &layer.paths {
            assert!(path.len() >= 2);
            let mid = layer::geom::vec::Vec2::new(
                (path[0].x + path[1].x) * 0.5,
                (path[0].y + path[1].y) * 0.5,
            );
            let under = job.supports.facets.iter().any(|f| {
                if f.bridge {
                    return false;
                }
                let (lo, hi) = layer::geom::poly::bounds_2d(&f.projected);
                mid.x >= lo.x - margin
                    && mid.x <= hi.x + margin
                    && mid.y >= lo.y - margin
                    && mid.y <= hi.y + margin
                    && job.model.layers[layer.layer_index].z_top <= f.lowest_z + 1e-6
            });
            assert!(under, "support path {path:?} is not under an overhang");
            let ml = &job.model.layers[layer.layer_index];
            assert!(
                !ml.contains_point(mid),
                "support intersects the part on layer {}",
                layer.layer_index
            );
        }
    }
}

#[test]
fn bridges_span_between_anchors() {
    let mesh = stilt_bridge();
    let mut s = SliceSettings::default();
    s.layer_height = 0.5;
    s.first_layer_height = 0.5;
    s.wall_count = 1;
    s.infill_density = 0.2;
    s.support_enabled = true;
    s.support_angle_deg = 60.0;
    s.bridge_max_span = 40.0;
    s.skirt_loops = 0;
    let job = run_job(mesh, s).unwrap();
    assert!(!job.supports.bridges.is_empty(), "no bridges detected");
    for b in &job.supports.bridges {
        let len = b.points[0].distance(b.points[1]);
        assert!(len >= 1.0 && len <= s.bridge_max_span, "bad bridge {len}");
        assert!(b.layer_index < job.model.layers.len());
        if b.layer_index > 0 {
            let below = &job.model.layers[b.layer_index - 1];
            // The gap must be empty below, and the anchors must sit on solid
            // spans of the supporting layer.
            let mid = b.points[0].lerp(b.points[1], 0.5);
            assert!(!below.contains_point(mid), "bridge midpoint is supported");
            let left = layer::geom::vec::Vec2::new(b.points[0].x - 0.05, b.points[0].y);
            let right = layer::geom::vec::Vec2::new(b.points[1].x + 0.05, b.points[1].y);
            assert!(
                below.contains_point(left) || below.contains_point(right),
                "bridge has no anchor"
            );
        }
    }
}

#[test]
fn deterministic_slice_and_gcode_hashes() {
    let make = || {
        let mut s = SliceSettings::default();
        s.layer_height = 0.4;
        s.first_layer_height = 0.4;
        s.infill_pattern = layer::fill::infill::InfillPattern::Gyroid;
        s.infill_density = 0.2;
        s.support_enabled = true;
        run_job(Mesh::sphere(12.0, 20, 24), s).unwrap()
    };
    let a = make();
    let b = make();
    assert_eq!(a.analysis.slice_hash, b.analysis.slice_hash);
    assert_eq!(a.analysis.gcode_hash, b.analysis.gcode_hash);
    assert_eq!(a.gcode, b.gcode);
    assert_eq!(a.analysis.layer_count, b.analysis.layer_count);
}

#[test]
fn settings_and_profile_mismatch_is_safe() {
    let mut s = SliceSettings::for_printer(PrinterProfile::VORON_02);
    s.line_width = 0.2;
    s.layer_height = 0.4;
    s.first_layer_height = 0.4;
    let job = run_job(Mesh::cube(4.0), s).unwrap();
    assert!(job.settings.effective_line_width() >= 0.08);
    assert_eq!(job.analysis.out_of_bounds, 0);
}

#[test]
fn gcode_parser_simulation_agrees_with_writer() {
    use layer::gcode::sim::{simulate, SimOptions};
    let mut s = SliceSettings::default();
    s.layer_height = 0.5;
    s.first_layer_height = 0.5;
    let job = run_job(Mesh::cube(12.0), s).unwrap();
    let p = parse_gcode(&job.gcode).unwrap();
    let sim = simulate(&p, SimOptions::for_printer(s.printer));
    assert!(sim.total_time_s > 0.0);
    assert!(sim.filament_length > 0.0);
    assert!(
        (sim.filament_length - job.analysis.filament_length).abs()
            < 0.02 * job.analysis.filament_length.max(1e-6)
    );
    assert_eq!(sim.out_of_bounds, 0);
    assert!(sim.within_bounds(s.printer));
}

#[test]
fn rotation_and_scale_change_the_printed_orientation_but_conserve_volume() {
    let mut s = SliceSettings::default();
    s.layer_height = 0.4;
    s.first_layer_height = 0.4;
    s.wall_count = 1;
    s.infill_density = 0.2;
    s.skirt_loops = 0;
    let plain = run_job(Mesh::cube(20.0), s).unwrap();
    s.rotation_z_deg = 45.0;
    s.scale_percent = 50.0;
    let transformed = run_job(Mesh::cube(20.0), s).unwrap();
    let expected = plain.analysis.mesh_volume / 8.0;
    assert!(
        (transformed.analysis.mesh_volume - expected).abs() / expected < 1e-6,
        "{} vs {}",
        transformed.analysis.mesh_volume,
        expected
    );
    assert!(transformed.analysis.volume_error_pct < 0.1);
    assert_eq!(transformed.analysis.out_of_bounds, 0);
    let size = transformed.mesh_stats.bounds.size();
    let diagonal = 20.0 * std::f64::consts::SQRT_2 * 0.5;
    assert!((size.x - diagonal).abs() < 1e-5, "{size:?}");
    assert!((size.y - diagonal).abs() < 1e-5, "{size:?}");
    assert!((size.z - 10.0).abs() < 1e-5, "{size:?}");
    let p = parse_gcode(&transformed.gcode).unwrap();
    assert!(p.extruded_length > 0.0);
    assert_eq!(transformed.simulation.out_of_bounds, 0);
}
