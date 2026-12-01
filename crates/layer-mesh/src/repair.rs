//! Mesh repair: welding, degenerates, duplicate faces, orientation, holes and
//! non-manifold edges.
//!
//! The repair pipeline is deterministic and bounded. It never invents geometry
//! except when filling a closed boundary loop, and every fill is reported.

use crate::mesh::{boundary_loops, polygon_normal, Mesh};
use layer_geom::poly;
use layer_geom::vec::{Vec2, Vec3};
use std::collections::{HashMap, HashSet, VecDeque};

/// Options controlling the repair pipeline.
#[derive(Debug, Clone, Copy)]
pub struct RepairOptions {
    pub weld_vertices: bool,
    pub weld_eps: f64,
    pub remove_degenerate: bool,
    pub remove_duplicate_faces: bool,
    pub fix_orientation: bool,
    pub repair_non_manifold: bool,
    pub fill_holes: bool,
    pub max_hole_edges: usize,
    pub max_fill_loops: usize,
}

impl Default for RepairOptions {
    fn default() -> Self {
        RepairOptions {
            weld_vertices: true,
            weld_eps: 1.0e-5,
            remove_degenerate: true,
            remove_duplicate_faces: true,
            fix_orientation: true,
            repair_non_manifold: true,
            fill_holes: true,
            max_hole_edges: 10_000,
            max_fill_loops: 64,
        }
    }
}

/// A summary of what the repair pass changed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RepairReport {
    pub input_vertices: usize,
    pub input_triangles: usize,
    pub output_vertices: usize,
    pub output_triangles: usize,
    pub welded_vertices: usize,
    pub removed_degenerate: usize,
    pub removed_duplicate_faces: usize,
    pub removed_non_manifold_faces: usize,
    pub filled_holes: usize,
    pub added_fill_triangles: usize,
    pub flipped_faces: usize,
    pub watertight_before: bool,
    pub watertight_after: bool,
    pub manifold_before: bool,
    pub manifold_after: bool,
    pub boundary_loops_before: usize,
    pub boundary_loops_after: usize,
    pub non_manifold_edges_before: usize,
    pub non_manifold_edges_after: usize,
    pub volume_before: f64,
    pub volume_after: f64,
    pub warnings: Vec<String>,
}

impl RepairReport {
    /// True if the repaired mesh is ready for slicing (watertight and
    /// manifold). Open geometry can still be sliced, but the result is not a
    /// solid.
    pub fn clean(&self) -> bool {
        self.watertight_after && self.manifold_after
    }

    pub fn summary(&self) -> String {
        format!(
            "{} -> {} tris, {} welded, {} degenerate, {} dup, {} holes filled, watertight {}",
            self.input_triangles,
            self.output_triangles,
            self.welded_vertices,
            self.removed_degenerate,
            self.removed_duplicate_faces,
            self.filled_holes,
            self.watertight_after
        )
    }
}

fn snapshot(mesh: &Mesh) -> (bool, bool, usize, usize, f64) {
    (
        mesh.is_watertight(),
        mesh.is_manifold(),
        boundary_loops(mesh).len(),
        mesh.non_manifold_edges().len(),
        mesh.volume(),
    )
}

/// Run the repair pipeline in place.
pub fn repair(mesh: &mut Mesh, opts: RepairOptions) -> RepairReport {
    let mut report = RepairReport {
        input_vertices: mesh.vertices.len(),
        input_triangles: mesh.triangles.len(),
        ..Default::default()
    };
    let (wt, mf, bl, nm, vol) = snapshot(mesh);
    report.watertight_before = wt;
    report.manifold_before = mf;
    report.boundary_loops_before = bl;
    report.non_manifold_edges_before = nm;
    report.volume_before = vol;

    if opts.weld_vertices {
        report.welded_vertices = mesh.weld(opts.weld_eps);
    }
    if opts.remove_degenerate {
        report.removed_degenerate = remove_degenerate_faces(mesh, opts.weld_eps.max(1e-12));
    }
    if opts.remove_duplicate_faces {
        report.removed_duplicate_faces = remove_duplicate_faces(mesh);
    }
    mesh.compact();

    if opts.fix_orientation {
        report.flipped_faces += orient_consistently(mesh);
    }

    if opts.repair_non_manifold {
        let removed = remove_non_manifold_faces(mesh, 8);
        if removed > 0 {
            report.removed_non_manifold_faces += removed;
            mesh.compact();
            if opts.fix_orientation {
                report.flipped_faces += orient_consistently(mesh);
            }
        }
    }

    if opts.fill_holes {
        let (loops, tris) = fill_boundary_holes(mesh, opts.max_hole_edges, opts.max_fill_loops);
        report.filled_holes = loops;
        report.added_fill_triangles = tris;
        if report.filled_holes > 0 {
            mesh.compact();
            if opts.fix_orientation {
                report.flipped_faces += orient_consistently(mesh);
            }
        }
    }

    if opts.fix_orientation {
        // Final pass flips each disconnected component to positive volume.
        let flipped = orient_components_outward(mesh);
        report.flipped_faces += flipped;
    }

    let (wt, mf, bl, nm, vol) = snapshot(mesh);
    report.watertight_after = wt;
    report.manifold_after = mf;
    report.boundary_loops_after = bl;
    report.non_manifold_edges_after = nm;
    report.volume_after = vol;
    report.output_vertices = mesh.vertices.len();
    report.output_triangles = mesh.triangles.len();

    if !report.watertight_after {
        report
            .warnings
            .push(format!("mesh is not watertight ({} boundary loops)", bl));
    }
    if !report.manifold_after {
        report
            .warnings
            .push(format!("mesh has {} non-manifold edges", nm));
    }
    if report.output_triangles == 0 {
        report.warnings.push("repair removed all triangles".into());
    }
    if report.filled_holes >= opts.max_fill_loops {
        report
            .warnings
            .push("hole filling stopped at the loop limit".into());
    }
    report
}

/// Remove faces with repeated indices, zero area, or non-finite coordinates.
pub fn remove_degenerate_faces(mesh: &mut Mesh, area_eps: f64) -> usize {
    let before = mesh.triangles.len();
    mesh.triangles.retain(|t| {
        if t[0] == t[1] || t[1] == t[2] || t[0] == t[2] {
            return false;
        }
        let a = mesh.vertices[t[0] as usize];
        let b = mesh.vertices[t[1] as usize];
        let c = mesh.vertices[t[2] as usize];
        if !a.is_finite() || !b.is_finite() || !c.is_finite() {
            return false;
        }
        (b - a).cross(c - a).length() > area_eps
    });
    before - mesh.triangles.len()
}

/// Remove duplicate triangles, including reversed copies? Reversed copies are
/// distinct surface patches in a valid mesh (back-to-back sheets), so only
/// exact duplicates are removed.
pub fn remove_duplicate_faces(mesh: &mut Mesh) -> usize {
    let before = mesh.triangles.len();
    let mut seen: HashSet<[u32; 3]> = HashSet::with_capacity(before);
    mesh.triangles.retain(|t| {
        let mut k = *t;
        k.sort_unstable();
        seen.insert(k)
    });
    before - mesh.triangles.len()
}

/// Adjacency between faces across manifold edges.
struct EdgeAdjacency {
    /// (other_face, needs_flip)
    adjacency: HashMap<u32, Vec<(u32, bool)>>,
}

fn build_adjacency(mesh: &Mesh) -> EdgeAdjacency {
    // Undirected edge -> list of (face, direction).
    let mut map: HashMap<(u32, u32), Vec<(u32, bool)>> = HashMap::new();
    for (fi, t) in mesh.triangles.iter().enumerate() {
        for i in 0..3 {
            let a = t[i];
            let b = t[(i + 1) % 3];
            if a == b {
                continue;
            }
            let key = if a < b { (a, b) } else { (b, a) };
            map.entry(key).or_default().push((fi as u32, a < b));
        }
    }
    let mut adjacency: HashMap<u32, Vec<(u32, bool)>> = HashMap::new();
    for (_, uses) in map {
        if uses.len() == 2 {
            let (f0, d0) = uses[0];
            let (f1, d1) = uses[1];
            // Neighbours agree when their directions along the shared edge are
            // opposite (d0 != d1). Flip the neighbour when they agree.
            let flip = d0 == d1;
            adjacency.entry(f0).or_default().push((f1, flip));
            adjacency.entry(f1).or_default().push((f0, flip));
        }
    }
    EdgeAdjacency { adjacency }
}

/// Make face orientations consistent across shared edges using BFS over each
/// connected component. Returns the number of faces flipped.
pub fn orient_consistently(mesh: &mut Mesh) -> usize {
    let adj = build_adjacency(mesh);
    let n = mesh.triangles.len();
    let mut visited = vec![false; n];
    let mut flip_state = vec![false; n];
    let mut flipped = 0;
    let mut queue = VecDeque::new();
    let mut order: Vec<u32> = (0..n as u32).collect();
    order.sort_by_key(|&f| {
        let t = mesh.triangles[f as usize];
        (
            t[0].min(t[1]).min(t[2]),
            t[0] as u64 + t[1] as u64 + t[2] as u64,
        )
    });
    for start in order {
        let s = start as usize;
        if visited[s] {
            continue;
        }
        visited[s] = true;
        queue.push_back(start);
        while let Some(f) = queue.pop_front() {
            let f_flipped = flip_state[f as usize];
            if let Some(neigh) = adj.adjacency.get(&f) {
                for &(g, same_direction) in neigh {
                    let gi = g as usize;
                    if visited[gi] {
                        continue;
                    }
                    visited[gi] = true;
                    // Neighbours are consistent when they traverse the shared
                    // edge in opposite directions. If the current face has
                    // been flipped, the requirement for the neighbour flips
                    // with it.
                    let want_flip = f_flipped ^ same_direction;
                    if want_flip {
                        mesh.triangles[gi].swap(1, 2);
                        flip_state[gi] = true;
                        flipped += 1;
                    }
                    queue.push_back(g);
                }
            }
        }
    }
    flipped
}

/// Flip each disconnected component so its signed volume is positive.
pub fn orient_components_outward(mesh: &mut Mesh) -> usize {
    let adj = build_adjacency(mesh);
    let n = mesh.triangles.len();
    let mut visited = vec![false; n];
    let mut flipped = 0;
    let mut queue = VecDeque::new();
    let mut order: Vec<u32> = (0..n as u32).collect();
    order.sort_unstable();
    for start in order {
        let s = start as usize;
        if visited[s] {
            continue;
        }
        visited[s] = true;
        queue.push_back(start);
        let mut comp = vec![start];
        while let Some(f) = queue.pop_front() {
            if let Some(neigh) = adj.adjacency.get(&f) {
                for &(g, _) in neigh {
                    if !visited[g as usize] {
                        visited[g as usize] = true;
                        queue.push_back(g);
                        comp.push(g);
                    }
                }
            }
        }
        let vol: f64 = comp.iter().map(|&f| mesh.triangle_volume(f as usize)).sum();
        if vol < 0.0 {
            for &f in &comp {
                mesh.triangles[f as usize].swap(1, 2);
                flipped += 1;
            }
        }
    }
    flipped
}

/// Remove faces that make an edge non-manifold. For each over-used edge the
/// pair of incident faces with the most opposed normals is kept and the rest
/// are deleted, creating a boundary that the hole filler can close. Iterates
/// until the mesh is manifold or `passes` is exhausted. Returns removed faces.
pub fn remove_non_manifold_faces(mesh: &mut Mesh, passes: usize) -> usize {
    let mut removed = 0;
    for _ in 0..passes {
        let bad = mesh.non_manifold_edges();
        if bad.is_empty() {
            break;
        }
        let mut to_remove: HashSet<u32> = HashSet::new();
        for edge in bad {
            let mut incident: Vec<(u32, Vec3)> = Vec::new();
            for (fi, t) in mesh.triangles.iter().enumerate() {
                let has = t.iter().enumerate().any(|(i, &id)| {
                    let next = t[(i + 1) % 3];
                    (id == edge.0 && next == edge.1) || (id == edge.1 && next == edge.0)
                });
                if has {
                    if let Some(n) = mesh.face_normal(fi) {
                        incident.push((fi as u32, n));
                    } else {
                        to_remove.insert(fi as u32);
                    }
                }
            }
            if incident.len() < 2 {
                continue;
            }
            // Choose the most anti-parallel pair.
            let mut best = (0usize, 0usize);
            let mut best_dot = f64::INFINITY;
            for i in 0..incident.len() {
                for j in (i + 1)..incident.len() {
                    let d = incident[i].1.dot(incident[j].1);
                    if d < best_dot {
                        best_dot = d;
                        best = (i, j);
                    }
                }
            }
            let keep = [incident[best.0].0, incident[best.1].0];
            for (fi, _) in &incident {
                if !keep.contains(fi) {
                    to_remove.insert(*fi);
                }
            }
        }
        if to_remove.is_empty() {
            break;
        }
        let before = mesh.triangles.len();
        let mut i = 0u32;
        mesh.triangles.retain(|_| {
            let keep = !to_remove.contains(&i);
            i += 1;
            keep
        });
        let n = before - mesh.triangles.len();
        removed += n;
        if n == 0 {
            break;
        }
        mesh.compact();
    }
    removed
}

/// Triangulate one boundary loop and append faces. The fill uses reversed loop
/// order so its winding matches the surrounding surface. Returns whether a
/// fill was added.
fn fill_one_hole(mesh: &mut Mesh, ids: &[u32]) -> usize {
    let n = ids.len();
    if n < 3 || n > mesh.vertices.len() {
        return 0;
    }
    // A loop that revisits a vertex (a figure-eight or two holes touching at a
    // vertex) cannot be filled with a simple fan without creating a
    // non-manifold edge. Leave it open and let the report explain.
    let mut seen = HashSet::with_capacity(n);
    if ids.iter().any(|id| !seen.insert(*id)) {
        return 0;
    }
    // Reverse the directed boundary loop; that is the orientation the missing
    // surface must have.
    let pts3: Vec<Vec3> = ids
        .iter()
        .rev()
        .map(|&i| mesh.vertices[i as usize])
        .collect();
    let normal = polygon_normal(&pts3);
    if normal.length() < 0.5 {
        return 0;
    }
    // Project to the dominant plane with an orientation-preserving basis.
    let ax = normal.x.abs();
    let ay = normal.y.abs();
    let az = normal.z.abs();
    let (u, v, sign): (usize, usize, f64) = if az >= ax && az >= ay {
        (0, 1, normal.z.signum())
    } else if ay >= ax {
        (0, 2, normal.y.signum())
    } else {
        (1, 2, normal.x.signum())
    };
    let project = |p: Vec3| -> Vec2 {
        let c = [p.x, p.y, p.z];
        if sign >= 0.0 {
            Vec2::new(c[u], c[v])
        } else {
            Vec2::new(c[v], c[u])
        }
    };
    let pts2: Vec<Vec2> = pts3.iter().map(|&p| project(p)).collect();
    let mut cleaned = pts2.clone();
    poly::dedup_points(&mut cleaned, 1e-9);
    if cleaned.len() != n {
        // Dropping points would invalidate the index mapping back to the mesh.
        // Such micro-loops are better left open than filled incorrectly.
        return 0;
    }
    // Ear clipping needs simple polygons. Reject obviously bad projections and
    // fall back to a centroid fan for mildly non-planar loops.
    let mut tris = if poly::self_intersects(&cleaned) {
        Vec::new()
    } else {
        poly::triangulate(&cleaned)
    };
    let mut added = 0;
    if !tris.is_empty() {
        for [a, b, c] in tris.drain(..) {
            if a == b || b == c || a == c || a >= n || b >= n || c >= n {
                continue;
            }
            mesh.triangles
                .push([ids[n - 1 - a], ids[n - 1 - b], ids[n - 1 - c]]);
            added += 1;
        }
    } else {
        // Fan from the centroid. A new vertex is appended; this is only used
        // for non-planar or near-degenerate loops and is reported.
        let mut centroid = Vec3::ZERO;
        for &p in &pts3 {
            centroid += p;
        }
        centroid = centroid / pts3.len() as f64;
        let ci = mesh.vertices.len() as u32;
        if ci == u32::MAX {
            return 0;
        }
        mesh.vertices.push(centroid);
        for i in 0..n {
            let a = ids[n - 1 - i];
            let b = ids[n - 1 - ((i + 1) % n)];
            mesh.triangles.push([ci, a, b]);
            added += 1;
        }
    }
    added
}

/// Fill all closed boundary loops up to the limits. Returns (loops filled,
/// triangles added).
pub fn fill_boundary_holes(mesh: &mut Mesh, max_edges: usize, max_loops: usize) -> (usize, usize) {
    let loops = boundary_loops(mesh);
    let mut filled = 0;
    let mut added = 0;
    for ids in loops.into_iter().take(max_loops) {
        if ids.len() < 3 || ids.len() > max_edges {
            continue;
        }
        let n = fill_one_hole(mesh, &ids);
        if n > 0 {
            filled += 1;
            added += n;
        }
    }
    (filled, added)
}

/// A quick health summary used by the studio.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MeshHealth {
    pub watertight: bool,
    pub manifold: bool,
    pub boundary_edges: usize,
    pub non_manifold_edges: usize,
    pub volume: f64,
}

pub fn health(mesh: &Mesh) -> MeshHealth {
    MeshHealth {
        watertight: mesh.is_watertight(),
        manifold: mesh.is_manifold(),
        boundary_edges: mesh.boundary_edges().len(),
        non_manifold_edges: mesh.non_manifold_edges().len(),
        volume: mesh.volume(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cube_is_already_clean() {
        let mut m = Mesh::cube(10.0);
        let r = repair(&mut m, RepairOptions::default());
        assert!(r.watertight_before);
        assert!(r.watertight_after);
        assert_eq!(r.removed_degenerate, 0);
        assert_eq!(r.filled_holes, 0);
        assert!((r.volume_after - 1000.0).abs() < 1e-9);
        assert!(r.clean());
    }

    #[test]
    fn open_box_is_closed() {
        let mut m = Mesh::open_box(10.0);
        assert!(!m.is_watertight());
        let r = repair(&mut m, RepairOptions::default());
        assert!(r.filled_holes >= 1, "{r:?}");
        assert!(r.watertight_after, "repair failed: {r:?}");
        assert!((m.volume() - 1000.0).abs() < 1e-6);
        assert!(m.is_watertight());
    }

    #[test]
    fn duplicate_and_degenerate_faces_removed() {
        let mut m = Mesh::cube(4.0);
        let t = m.triangles[3];
        m.triangles.push(t);
        m.triangles.push([0, 0, 1]);
        let r = repair(&mut m, RepairOptions::default());
        assert_eq!(r.removed_duplicate_faces, 1);
        assert_eq!(r.removed_degenerate, 1);
        assert!(r.watertight_after);
        assert!((m.volume() - 64.0).abs() < 1e-9);
    }

    #[test]
    fn inconsistent_orientation_is_fixed() {
        let mut m = Mesh::cube(6.0);
        m.triangles[0].swap(1, 2);
        m.triangles[5].swap(1, 2);
        assert!(!m.is_watertight());
        let r = repair(&mut m, RepairOptions::default());
        assert!(r.flipped_faces >= 2);
        assert!(m.is_watertight());
        assert!((m.volume() - 216.0).abs() < 1e-6);
    }

    #[test]
    fn globally_inverted_mesh_is_flipped() {
        let mut m = Mesh::cube(5.0);
        m.flip();
        assert!(m.signed_volume() < 0.0);
        let r = repair(&mut m, RepairOptions::default());
        assert!(r.flipped_faces > 0);
        assert!(m.signed_volume() > 0.0);
        assert!((m.volume() - 125.0).abs() < 1e-9);
    }

    #[test]
    fn non_manifold_fin_is_removed() {
        let mut m = Mesh::cube(10.0);
        // A fin sharing edge 0-1 with the bottom and front faces.
        m.vertices.push(Vec3::new(10.0, 0.0, 20.0));
        m.triangles.push([0, 1, 8]);
        assert_eq!(m.non_manifold_edges().len(), 1);
        let r = repair(&mut m, RepairOptions::default());
        assert!(r.removed_non_manifold_faces >= 1, "{r:?}");
        assert!(
            m.is_manifold(),
            "still non-manifold: {:?}",
            m.non_manifold_edges()
        );
        assert!(m.is_watertight(), "not watertight after fin removal: {r:?}");
    }

    #[test]
    fn hole_limit_is_respected() {
        let mut m = Mesh::open_box(10.0);
        let opts = RepairOptions {
            fill_holes: false,
            ..Default::default()
        };
        let r = repair(&mut m, opts);
        assert_eq!(r.filled_holes, 0);
        assert!(!m.is_watertight());
        assert!(!r.warnings.is_empty());
    }

    #[test]
    fn repair_is_deterministic() {
        let make = || {
            let mut m = Mesh::open_box(3.0);
            m.triangles[2].swap(1, 2);
            repair(&mut m, RepairOptions::default());
            let mut bytes = Vec::new();
            for v in &m.vertices {
                bytes.extend_from_slice(&v.x.to_le_bytes());
                bytes.extend_from_slice(&v.y.to_le_bytes());
                bytes.extend_from_slice(&v.z.to_le_bytes());
            }
            for t in &m.triangles {
                for i in t {
                    bytes.extend_from_slice(&i.to_le_bytes());
                }
            }
            bytes
        };
        assert_eq!(make(), make());
    }

    #[test]
    fn multiple_holes() {
        let mut m = Mesh::cube(10.0);
        // Remove the top and bottom faces, then repair both.
        m.triangles.drain(0..2);
        m.triangles.drain(0..2);
        let r = repair(&mut m, RepairOptions::default());
        assert!(r.filled_holes >= 2, "{r:?}");
        assert!(m.is_watertight(), "{r:?}");
        assert!((m.volume() - 1000.0).abs() < 1e-5);
    }

    #[test]
    fn health_report() {
        let m = Mesh::open_box(2.0);
        let h = health(&m);
        assert!(!h.watertight);
        assert!(h.boundary_edges > 0);
        assert!(h.volume > 0.0);
    }
}
