//! Project acceptance invariants: one hundred closed meshes must slice into
//! closed, non-self-intersecting, correctly nested contours with conserved
//! volume. Everything here is internal — there is no external oracle.

use layer::geom::poly;
use layer::geom::vec::Vec3;
use layer::geom::{fnv1a, Rng};
use layer::mesh::shapes::random_primitive;
use layer::mesh::Mesh;
use layer::slice::plane::slice_uniform;

fn mesh_set() -> Vec<(&'static str, Mesh)> {
    let mut rng = Rng::new(0x51ce_0001);
    let mut out: Vec<(&'static str, Mesh)> = Vec::new();
    for i in 0..20 {
        let sx = rng.range(4.0, 30.0);
        let sy = rng.range(4.0, 30.0);
        let sz = rng.range(4.0, 30.0);
        out.push((
            "box",
            Mesh::box_mesh(Vec3::new(0.0, 0.0, 0.0), Vec3::new(sx, sy, sz)),
        ));
        let _ = i;
    }
    for i in 0..20 {
        let mut m = Mesh::cylinder(
            rng.range(2.0, 14.0),
            rng.range(4.0, 30.0),
            16 + (i % 5) * 4,
        );
        m.rotate_z(rng.range(0.0, std::f64::consts::TAU));
        out.push(("cylinder", m));
    }
    for i in 0..20 {
        let mut m = Mesh::sphere(rng.range(3.0, 14.0), 10 + i % 5, 16 + (i % 4) * 4);
        m.translate(Vec3::new(0.0, 0.0, rng.range(5.0, 30.0)));
        out.push(("sphere", m));
    }
    for i in 0..20 {
        let mut m = Mesh::torus(
            rng.range(6.0, 16.0),
            rng.range(1.5, 4.0),
            20 + (i % 4) * 4,
            10 + (i % 3) * 2,
        );
        m.translate(Vec3::new(0.0, 0.0, rng.range(2.0, 20.0)));
        out.push(("torus", m));
    }
    for i in 0..10 {
        let mut m = if i % 2 == 0 {
            Mesh::pyramid(rng.range(6.0, 20.0), rng.range(5.0, 20.0))
        } else {
            Mesh::tetrahedron(rng.range(6.0, 20.0))
        };
        m.rotate_z(rng.range(0.0, std::f64::consts::TAU));
        out.push(("pyramid", m));
    }
    for i in 0..10 {
        out.push(("random", random_primitive(&mut rng, 100 + i)));
    }
    out
}

fn slice_hash(model: &layer::slice::plane::SlicedModel) -> u64 {
    let mut bytes = Vec::new();
    for layer in &model.layers {
        for c in &layer.contours {
            for p in &c.points {
                bytes.extend_from_slice(&p.x.to_bits().to_le_bytes());
                bytes.extend_from_slice(&p.y.to_bits().to_le_bytes());
            }
        }
    }
    fnv1a(&bytes)
}

#[test]
fn one_hundred_meshes_slice_closed_and_clean() {
    let meshes = mesh_set();
    assert_eq!(meshes.len(), 100);
    let mut total_layers = 0usize;
    let mut max_volume_error: f64 = 0.0;
    let mut volume_error_sum = 0.0;
    for (kind, mesh) in &meshes {
        assert!(mesh.is_watertight(), "{kind} fixture is not watertight");
        let model = slice_uniform(mesh, 0.25)
            .unwrap_or_else(|e| panic!("{kind}: slice failed: {e}"));
        assert!(model.layer_count() > 0, "{kind}: no layers");
        assert_eq!(model.open_chains, 0, "{kind}: open chains");
        total_layers += model.layer_count();
        for layer in &model.layers {
            assert!(
                layer.area() > 0.0,
                "{kind}: layer {} has non-positive area",
                layer.index
            );
            for c in &layer.contours {
                assert!(c.points.len() >= 3, "{kind}: short contour");
                assert!(c.area > 0.0, "{kind}: zero-area contour");
                for p in &c.points {
                    assert!(p.is_finite(), "{kind}: non-finite contour point");
                    assert!(
                        p.x.abs() < 1_000.0 && p.y.abs() < 1_000.0,
                        "{kind}: runaway contour point"
                    );
                }
                assert_eq!(
                    poly::count_self_intersections(&c.points, 1),
                    0,
                    "{kind}: self-intersection at layer {}",
                    layer.index
                );
                if c.is_hole() {
                    assert!(!c.is_ccw(), "{kind}: hole is not clockwise");
                } else {
                    assert!(c.is_ccw(), "{kind}: outer contour is not counter-clockwise");
                }
            }
            // Holes must lie inside an exterior contour and not inside another
            // contour of the same parity.
            let exts: Vec<&layer::slice::Contour> = layer.outer().collect();
            assert!(!exts.is_empty(), "{kind}: layer without an exterior");
            for hole in layer.holes() {
                let inside = exts.iter().any(|c| c.contains(hole.points[0]));
                assert!(inside, "{kind}: hole outside every exterior");
            }
        }
        let expected = mesh.volume();
        let actual = model.volume();
        let err = if expected > 1e-9 {
            (actual - expected).abs() / expected * 100.0
        } else {
            0.0
        };
        volume_error_sum += err;
        max_volume_error = max_volume_error.max(err);
        assert!(
            err < 1.0,
            "{kind}: slice volume error {err:.3}% ({} vs {})",
            actual,
            expected
        );
        if *kind == "box" || *kind == "cylinder" {
            assert!(
                err < 0.1,
                "{kind}: prism volume error {err:.4}% exceeds 0.1%"
            );
        }
        // Determinism.
        let again = slice_uniform(mesh, 0.25).unwrap();
        assert_eq!(slice_hash(&model), slice_hash(&again), "{kind}: not deterministic");
    }
    assert!(total_layers > 1000, "only {total_layers} layers");
    assert!(volume_error_sum / 100.0 < 1.5, "mean error too high");
    // Keep the maximum visible in the test log for the final report.
    eprintln!(
        "100 meshes: {total_layers} layers, mean volume error {:.4}%, max {:.4}%",
        volume_error_sum / 100.0,
        max_volume_error
    );
}

#[test]
fn layer_contours_do_not_overlap_across_components() {
    // Two disjoint cubes at different XY positions must slice into two
    // exterior contours per layer, not one merged wiggle.
    let mut mesh = Mesh::cube(10.0);
    let mut other = Mesh::cube(10.0);
    other.translate(Vec3::new(20.0, 0.0, 0.0));
    let base = mesh.vertices.len() as u32;
    mesh.vertices.extend_from_slice(&other.vertices);
    for t in &other.triangles {
        mesh.triangles.push([t[0] + base, t[1] + base, t[2] + base]);
    }
    let model = slice_uniform(&mesh, 1.0).unwrap();
    for layer in &model.layers {
        assert_eq!(layer.outer().count(), 2, "layer {}", layer.index);
        assert!((layer.area() - 200.0).abs() < 1e-6);
    }
}

#[test]
fn empty_and_degenerate_slices_fail_cleanly() {
    assert!(slice_uniform(&Mesh::default(), 0.2).is_err());
    let flat = Mesh::new(
        vec![
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 1.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        ],
        vec![[0, 1, 2]],
    );
    assert!(slice_uniform(&flat, 0.2).is_err());
}
