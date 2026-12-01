//! Repair properties: deliberately damaged closed meshes must be repaired to
//! watertight, outward, deterministic solids with a conserved approximate
//! volume. Uses only internal topology checks.

use layer::geom::vec::Vec3;
use layer::geom::Rng;
use layer::mesh::repair::{repair, RepairOptions};
use layer::mesh::{Mesh, MeshBuilder};

fn damaged(mut mesh: Mesh, rng: &mut Rng) -> Mesh {
    let n = mesh.triangles.len();
    // Remove one face to create a simple hole. Removing arbitrary patches can
    // produce boundary vertices of degree >2 (two holes meeting at a vertex);
    // that is a different, documented repair limitation.
    if mesh.triangles.len() > 4 {
        let i = rng.below(mesh.triangles.len() as u32) as usize;
        mesh.triangles.remove(i);
    }
    // Flip a few faces.
    for _ in 0..(1 + rng.below(3) as usize) {
        if !mesh.triangles.is_empty() {
            let i = rng.below(mesh.triangles.len() as u32) as usize;
            mesh.triangles[i].swap(1, 2);
        }
    }
    // Duplicate a face (repo: repair removes the duplicate).
    if n > 0 {
        let i = rng.below(n as u32) as usize;
        if i < mesh.triangles.len() {
            let t = mesh.triangles[i];
            mesh.triangles.push(t);
        }
    }
    // Add a degenerate face.
    if mesh.vertices.len() >= 2 {
        mesh.triangles.push([0, 0, 1]);
    }
    mesh
}

fn serialize(mesh: &Mesh) -> Vec<u8> {
    let mut out = Vec::new();
    for v in &mesh.vertices {
        out.extend_from_slice(&v.x.to_bits().to_le_bytes());
        out.extend_from_slice(&v.y.to_bits().to_le_bytes());
        out.extend_from_slice(&v.z.to_bits().to_le_bytes());
    }
    for t in &mesh.triangles {
        for i in t {
            out.extend_from_slice(&i.to_le_bytes());
        }
    }
    out
}

#[test]
fn damaged_closed_meshes_repair_watertight() {
    let mut rng = Rng::new(0x4e41_0001);
    let fixtures: Vec<Mesh> = vec![
        Mesh::cube(20.0),
        Mesh::box_mesh(Vec3::new(0.0, 0.0, 0.0), Vec3::new(24.0, 8.0, 14.0)),
        Mesh::cylinder(8.0, 20.0, 24),
        Mesh::sphere(12.0, 10, 16),
        Mesh::torus(14.0, 4.0, 24, 12),
        Mesh::pyramid(18.0, 18.0),
    ];
    for (case, base) in fixtures.into_iter().enumerate() {
        for trial in 0..8 {
            let expected = base.volume();
            let mut mesh = damaged(base.clone(), &mut rng);
            let mut twin = mesh.clone();
            let report = repair(&mut mesh, RepairOptions::default());
            repair(&mut twin, RepairOptions::default());
            assert_eq!(
                serialize(&mesh),
                serialize(&twin),
                "case {case} trial {trial}: not deterministic"
            );
            assert!(
                mesh.is_watertight(),
                "case {case} trial {trial}: not watertight ({report:?})"
            );
            assert!(
                mesh.is_manifold(),
                "case {case} trial {trial}: non-manifold"
            );
            assert!(mesh.signed_volume() > 0.0, "case {case}: inward volume");
            assert!(report.filled_holes > 0, "case {case}: no hole filled");
            let after = mesh.volume();
            let delta = (after - expected).abs() / expected.max(1e-9);
            assert!(
                delta < 0.05,
                "case {case} trial {trial}: expected {expected}, got {after}"
            );
            // Running repair again on an already-clean mesh keeps it clean and
            // does not meaningfully change the volume.
            let mut again = mesh.clone();
            let before_again = again.volume();
            repair(&mut again, RepairOptions::default());
            assert!(again.is_watertight());
            assert!((again.volume() - before_again).abs() / before_again.max(1e-9) < 1e-6);
        }
    }
}

#[test]
fn builder_welds_soup_and_preserves_volume() {
    for base in [
        Mesh::cube(10.0),
        Mesh::sphere(8.0, 8, 12),
        Mesh::cylinder(5.0, 12.0, 20),
    ] {
        let mut builder = MeshBuilder::new();
        for t in &base.triangles {
            let pts = [
                base.vertices[t[0] as usize],
                base.vertices[t[1] as usize],
                base.vertices[t[2] as usize],
            ];
            builder.add_triangle(pts);
        }
        let mesh = builder.finish();
        assert!(mesh.is_watertight());
        assert!((mesh.volume() - base.volume()).abs() < 1e-6);
        assert_eq!(mesh.triangles.len(), base.triangles.len());
    }
}

#[test]
fn repair_never_panics_on_degenerate_input() {
    let mut cases = Vec::new();
    cases.push(Mesh::new(vec![Vec3::ZERO], vec![]));
    cases.push(Mesh::new(
        vec![
            Vec3::ZERO,
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        ],
        vec![[0, 0, 1], [0, 1, 2], [2, 1, 0]],
    ));
    let mut m = Mesh::cube(1.0);
    m.vertices.push(Vec3::new(f64::NAN, 0.0, 0.0));
    m.triangles.push([0, 1, 8]);
    cases.push(m);
    for mut c in cases {
        let r = repair(&mut c, RepairOptions::default());
        let _ = r.summary();
        assert!(c
            .triangles
            .iter()
            .all(|t| t.iter().all(|&i| (i as usize) < c.vertices.len())));
    }
}
