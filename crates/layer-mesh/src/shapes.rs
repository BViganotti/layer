//! Parametric mesh fixtures used by the studio demo, tests and benchmarks.

use crate::mesh::{Mesh, MeshBuilder};
use layer_geom::vec::Vec3;
use layer_geom::Rng;

/// Build a closed solid of revolution from a profile of `(radius, z)` points
/// that starts and ends on the axis. Segments are welded by the builder, which
/// turns the zero-radius rings into single poles.
pub fn lathe(profile: &[(f64, f64)], segments: usize) -> Mesh {
    let n = segments.max(3);
    let mut builder = MeshBuilder::new();
    let point = |k: usize, i: usize| -> Vec3 {
        let (r, z) = profile[k];
        let a = i as f64 / n as f64 * std::f64::consts::TAU;
        Vec3::new(a.cos() * r, a.sin() * r, z)
    };
    for k in 0..profile.len().saturating_sub(1) {
        for i in 0..n {
            let j = (i + 1) % n;
            let p00 = point(k, i);
            let p01 = point(k, j);
            let p10 = point(k + 1, i);
            let p11 = point(k + 1, j);
            builder.add_triangle([p00, p11, p10]);
            builder.add_triangle([p00, p01, p11]);
        }
    }
    builder.finish()
}

/// The Studio demo model: a ribbed calibration knob with a domed top.
pub fn demo_knob(radius: f64, height: f64) -> Mesh {
    let r = radius;
    let h = height;
    let profile = vec![
        (0.0, 0.0),
        (r * 0.92, 0.0),
        (r, r * 0.10),
        (r, r * 0.22),
        (r * 0.82, r * 0.30),
        (r * 0.82, h * 0.70),
        (r * 0.95, h * 0.78),
        (r * 0.95, h * 0.86),
        (r * 0.70, h * 0.95),
        (r * 0.35, h),
        (0.0, h),
    ];
    let mut mesh = lathe(&profile, 48);
    // Flutes are not a boolean operation; instead the profile above gives the
    // model its characteristic stepped silhouette.
    mesh.translate(Vec3::new(0.0, 0.0, 0.0));
    mesh
}

/// A low-poly bracket: L shaped and extruded, useful for support demos.
pub fn demo_bracket(width: f64, depth: f64, height: f64, arm: f64) -> Mesh {
    let outline = vec![
        (0.0, 0.0),
        (width, 0.0),
        (width, arm),
        (arm, arm),
        (arm, height),
        (0.0, height),
    ];
    extrude_outline(&outline, depth)
}

fn extrude_outline(outline: &[(f64, f64)], depth: f64) -> Mesh {
    let n = outline.len();
    let mut verts = Vec::with_capacity(n * 2);
    for &(x, y) in outline {
        verts.push(Vec3::new(x, y, 0.0));
    }
    for &(x, y) in outline {
        verts.push(Vec3::new(x, y, depth));
    }
    let mut tris = Vec::new();
    // Side walls.
    for i in 0..n {
        let j = (i + 1) % n;
        let b0 = i as u32;
        let b1 = j as u32;
        let t0 = (n + i) as u32;
        let t1 = (n + j) as u32;
        tris.push([b0, b1, t1]);
        tris.push([b0, t1, t0]);
    }
    // Caps via fan from a centre (the L is star shaped around its centroid).
    let mut cx = 0.0;
    let mut cy = 0.0;
    for &(x, y) in outline {
        cx += x;
        cy += y;
    }
    cx /= n as f64;
    cy /= n as f64;
    let cb = verts.len() as u32;
    verts.push(Vec3::new(cx, cy, 0.0));
    let ct = verts.len() as u32;
    verts.push(Vec3::new(cx, cy, depth));
    for i in 0..n {
        let j = (i + 1) % n;
        tris.push([cb, j as u32, i as u32]);
        tris.push([ct, (n + i) as u32, (n + j) as u32]);
    }
    Mesh::new(verts, tris)
}

/// A calibrated tolerance test: a stack of three cubes with increasing size.
pub fn calibration_stack() -> Mesh {
    let mut out = Mesh::default();
    let sizes = [12.0, 16.0, 20.0];
    let mut z = 0.0;
    for s in sizes {
        let b = Mesh::box_mesh(
            Vec3::new(-s * 0.5, -s * 0.5, z),
            Vec3::new(s * 0.5, s * 0.5, z + 4.0),
        );
        append(&mut out, &b);
        z += 4.0;
    }
    out
}

fn append(dst: &mut Mesh, src: &Mesh) {
    let base = dst.vertices.len() as u32;
    dst.vertices.extend_from_slice(&src.vertices);
    for t in &src.triangles {
        dst.triangles.push([t[0] + base, t[1] + base, t[2] + base]);
    }
}

/// A random but well-formed box mesh. Deterministic for a given seed.
pub fn random_box(rng: &mut Rng) -> Mesh {
    let sx = rng.range(5.0, 40.0);
    let sy = rng.range(5.0, 40.0);
    let sz = rng.range(5.0, 40.0);
    let ox = rng.range(-20.0, 20.0);
    let oy = rng.range(-20.0, 20.0);
    Mesh::box_mesh(Vec3::new(ox, oy, 0.0), Vec3::new(ox + sx, oy + sy, sz))
}

/// One of several closed primitives selected deterministically.
pub fn random_primitive(rng: &mut Rng, index: usize) -> Mesh {
    let seed = rng.next_u64();
    let mut r = Rng::new(seed ^ (index as u64).wrapping_mul(0x9e37_79b9));
    let mut m = match index % 6 {
        0 => {
            let s = r.range(6.0, 30.0);
            Mesh::cube(s)
        }
        1 => Mesh::box_mesh(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(r.range(5.0, 30.0), r.range(5.0, 30.0), r.range(5.0, 30.0)),
        ),
        2 => Mesh::cylinder(r.range(3.0, 15.0), r.range(5.0, 30.0), 24 + (index % 5) * 4),
        3 => Mesh::sphere(r.range(4.0, 15.0), 12, 20),
        4 => Mesh::torus(r.range(8.0, 18.0), r.range(2.0, 5.0), 24, 12),
        _ => Mesh::pyramid(r.range(8.0, 25.0), r.range(5.0, 25.0)),
    };
    m.rotate_z(r.range(0.0, std::f64::consts::TAU));
    m.translate(Vec3::new(r.range(0.0, 10.0), r.range(0.0, 10.0), 0.0));
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bracket_is_closed() {
        let m = demo_bracket(30.0, 20.0, 30.0, 8.0);
        assert!(m.is_watertight());
        assert!(m.volume() > 0.0);
    }

    #[test]
    fn calibration_stack_is_closed() {
        let m = calibration_stack();
        assert!(m.is_watertight());
        assert!(m.volume() > 0.0);
    }

    #[test]
    fn random_primitives_are_closed() {
        let mut rng = Rng::new(1234);
        for i in 0..30 {
            let m = random_primitive(&mut rng, i);
            assert!(m.is_watertight(), "primitive {i} not watertight");
            assert!(m.volume() > 0.0);
        }
    }

    #[test]
    fn demo_knob_closed() {
        let m = demo_knob(10.0, 20.0);
        assert!(m.is_watertight());
    }
}
