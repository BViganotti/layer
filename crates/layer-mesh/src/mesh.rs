//! Indexed triangle mesh with topology, volume and fixture generation.

use layer_geom::poly;
use layer_geom::vec::{Vec2, Vec3};
use layer_geom::{Aabb, WELD_EPS};
use std::collections::HashMap;

/// An indexed triangle mesh in millimetres.
///
/// Triangles are counter-clockwise when viewed from outside. The mesh is not
/// guaranteed to be manifold until [`crate::repair::repair`] has run.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Mesh {
    pub vertices: Vec<Vec3>,
    pub triangles: Vec<[u32; 3]>,
}

/// How often a triangle edge is used, and with which direction.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EdgeUse {
    pub count: u32,
    pub forward: u32,
    pub backward: u32,
}

impl Mesh {
    pub fn new(vertices: Vec<Vec3>, triangles: Vec<[u32; 3]>) -> Mesh {
        Mesh {
            vertices,
            triangles,
        }
    }

    /// Build a mesh from an unindexed triangle soup, welding coincident
    /// vertices within [`WELD_EPS`].
    pub fn from_soup(soup: &[Vec3]) -> Mesh {
        let mut builder = MeshBuilder::new();
        for t in soup.chunks_exact(3) {
            builder.add_triangle([t[0], t[1], t[2]]);
        }
        builder.finish()
    }

    pub fn triangle_count(&self) -> usize {
        self.triangles.len()
    }

    pub fn vertex_count(&self) -> usize {
        self.vertices.len()
    }

    pub fn is_empty(&self) -> bool {
        self.triangles.is_empty()
    }

    pub fn triangle(&self, i: usize) -> Option<[Vec3; 3]> {
        let t = self.triangles.get(i)?;
        Some([
            *self.vertices.get(t[0] as usize)?,
            *self.vertices.get(t[1] as usize)?,
            *self.vertices.get(t[2] as usize)?,
        ])
    }

    pub fn vertex(&self, i: u32) -> Option<Vec3> {
        self.vertices.get(i as usize).copied()
    }

    pub fn bounds(&self) -> Aabb {
        Aabb::from_points(&self.vertices)
    }

    /// Signed volume via the divergence theorem. Positive for outward-facing
    /// closed meshes.
    pub fn signed_volume(&self) -> f64 {
        let mut v = 0.0;
        for t in &self.triangles {
            let (a, b, c) = (
                self.vertices[t[0] as usize],
                self.vertices[t[1] as usize],
                self.vertices[t[2] as usize],
            );
            v += a.dot(b.cross(c));
        }
        v / 6.0
    }

    pub fn volume(&self) -> f64 {
        self.signed_volume().abs()
    }

    pub fn surface_area(&self) -> f64 {
        let mut area = 0.0;
        for t in &self.triangles {
            let (a, b, c) = (
                self.vertices[t[0] as usize],
                self.vertices[t[1] as usize],
                self.vertices[t[2] as usize],
            );
            area += (b - a).cross(c - a).length() * 0.5;
        }
        area
    }

    pub fn face_normal(&self, i: usize) -> Option<Vec3> {
        let t = self.triangle(i)?;
        let n = (t[1] - t[0]).cross(t[2] - t[0]);
        let l = n.length();
        if l > 1e-15 {
            Some(n / l)
        } else {
            None
        }
    }

    pub fn face_area(&self, i: usize) -> f64 {
        match self.triangle(i) {
            Some(t) => (t[1] - t[0]).cross(t[2] - t[0]).length() * 0.5,
            None => 0.0,
        }
    }

    /// Map every undirected edge to its use count and direction balance.
    pub fn edge_uses(&self) -> HashMap<(u32, u32), EdgeUse> {
        let mut map: HashMap<(u32, u32), EdgeUse> =
            HashMap::with_capacity(self.triangles.len() * 3);
        for t in &self.triangles {
            for i in 0..3 {
                let a = t[i];
                let b = t[(i + 1) % 3];
                if a == b {
                    continue;
                }
                let key = if a < b { (a, b) } else { (b, a) };
                let e = map.entry(key).or_default();
                e.count += 1;
                if a < b {
                    e.forward += 1;
                } else {
                    e.backward += 1;
                }
            }
        }
        map
    }

    /// Directed boundary half-edges (used exactly once).
    pub fn boundary_edges(&self) -> Vec<(u32, u32)> {
        let uses = self.edge_uses();
        let mut out = Vec::new();
        for t in &self.triangles {
            for i in 0..3 {
                let a = t[i];
                let b = t[(i + 1) % 3];
                if a == b {
                    continue;
                }
                let key = if a < b { (a, b) } else { (b, a) };
                if uses.get(&key).map(|u| u.count) == Some(1) {
                    out.push((a, b));
                }
            }
        }
        out
    }

    pub fn non_manifold_edges(&self) -> Vec<(u32, u32)> {
        let uses = self.edge_uses();
        let mut out: Vec<(u32, u32)> = uses
            .into_iter()
            .filter(|(_, u)| u.count > 2)
            .map(|(k, _)| k)
            .collect();
        out.sort_unstable();
        out
    }

    /// True when every edge is used exactly twice in opposite directions.
    pub fn is_watertight(&self) -> bool {
        if self.triangles.is_empty() {
            return false;
        }
        for u in self.edge_uses().values() {
            if u.count != 2 || u.forward != 1 || u.backward != 1 {
                return false;
            }
        }
        true
    }

    /// True when every edge is used at most twice.
    pub fn is_manifold(&self) -> bool {
        self.edge_uses().values().all(|u| u.count <= 2)
    }

    pub fn boundary_loop_count(&self) -> usize {
        boundary_loops(self).len()
    }

    /// Remove unreferenced vertices and remap indices. Returns removal count.
    pub fn compact(&mut self) -> usize {
        let mut remap = vec![u32::MAX; self.vertices.len()];
        let mut kept = Vec::new();
        for t in &mut self.triangles {
            for id in t.iter_mut() {
                let old = *id as usize;
                if old >= self.vertices.len() {
                    // Should not happen for a well-formed mesh; leave as is.
                    continue;
                }
                if remap[old] == u32::MAX {
                    remap[old] = kept.len() as u32;
                    kept.push(self.vertices[old]);
                }
                *id = remap[old];
            }
        }
        let removed = self.vertices.len() - kept.len();
        self.vertices = kept;
        removed
    }

    /// Weld vertices closer than `eps`. Returns the number of vertices merged.
    pub fn weld(&mut self, eps: f64) -> usize {
        if self.vertices.is_empty() || eps <= 0.0 {
            return 0;
        }
        let cell = (eps * 2.0).max(1e-12);
        let mut map: HashMap<(i64, i64, i64), Vec<u32>> = HashMap::new();
        let mut remap = vec![0u32; self.vertices.len()];
        let mut kept: Vec<Vec3> = Vec::with_capacity(self.vertices.len());
        let before = self.vertices.len();
        for (i, &p) in self.vertices.iter().enumerate() {
            let k = (
                (p.x / cell).round() as i64,
                (p.y / cell).round() as i64,
                (p.z / cell).round() as i64,
            );
            let mut found = None;
            'search: for dx in -1..=1 {
                for dy in -1..=1 {
                    for dz in -1..=1 {
                        if let Some(list) = map.get(&(k.0 + dx, k.1 + dy, k.2 + dz)) {
                            for &id in list {
                                if kept[id as usize].distance(p) <= eps {
                                    found = Some(id);
                                    break 'search;
                                }
                            }
                        }
                    }
                }
            }
            let id = match found {
                Some(id) => id,
                None => {
                    let id = kept.len() as u32;
                    kept.push(p);
                    map.entry(k).or_default().push(id);
                    id
                }
            };
            remap[i] = id;
        }
        self.vertices = kept;
        for t in &mut self.triangles {
            t[0] = remap[t[0] as usize];
            t[1] = remap[t[1] as usize];
            t[2] = remap[t[2] as usize];
        }
        before - self.vertices.len()
    }

    pub fn translate(&mut self, d: Vec3) {
        for v in &mut self.vertices {
            *v += d;
        }
    }

    pub fn scale(&mut self, s: Vec3) {
        for v in &mut self.vertices {
            v.x *= s.x;
            v.y *= s.y;
            v.z *= s.z;
        }
    }

    pub fn rotate_z(&mut self, radians: f64) {
        let (s, c) = radians.sin_cos();
        for v in &mut self.vertices {
            let x = v.x * c - v.y * s;
            let y = v.x * s + v.y * c;
            v.x = x;
            v.y = y;
        }
    }

    pub fn rotate_x(&mut self, radians: f64) {
        let (s, c) = radians.sin_cos();
        for v in &mut self.vertices {
            let y = v.y * c - v.z * s;
            let z = v.y * s + v.z * c;
            v.y = y;
            v.z = z;
        }
    }

    pub fn rotate_y(&mut self, radians: f64) {
        let (s, c) = radians.sin_cos();
        for v in &mut self.vertices {
            let x = v.x * c + v.z * s;
            let z = -v.x * s + v.z * c;
            v.x = x;
            v.z = z;
        }
    }

    pub fn scale_uniform(&mut self, factor: f64) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        for v in &mut self.vertices {
            v.x *= factor;
            v.y *= factor;
            v.z *= factor;
        }
    }

    pub fn flip(&mut self) {
        for t in &mut self.triangles {
            t.swap(1, 2);
        }
    }

    /// Validate that indices are in range and coordinates finite.
    pub fn validate(&self) -> Result<(), String> {
        if self.vertices.len() > u32::MAX as usize {
            return Err("too many vertices".into());
        }
        for (i, v) in self.vertices.iter().enumerate() {
            if !v.is_finite() {
                return Err(format!("non-finite vertex {i}"));
            }
        }
        for (i, t) in self.triangles.iter().enumerate() {
            for &id in t {
                if id as usize >= self.vertices.len() {
                    return Err(format!("triangle {i} references missing vertex {id}"));
                }
            }
            if t[0] == t[1] || t[1] == t[2] || t[0] == t[2] {
                return Err(format!("triangle {i} is degenerate"));
            }
        }
        Ok(())
    }

    /// Signed volume contribution of one triangle.
    pub fn triangle_volume(&self, i: usize) -> f64 {
        match self.triangle(i) {
            Some([a, b, c]) => a.dot(b.cross(c)) / 6.0,
            None => 0.0,
        }
    }

    /// Project all triangles below `z` to 2D outlines is done in the slicing
    /// crate; this helper gives the XY footprint bounds.
    pub fn footprint_bounds(&self) -> (Vec2, Vec2) {
        let b = self.bounds();
        if b.is_empty() {
            (Vec2::ZERO, Vec2::ZERO)
        } else {
            (Vec2::new(b.min.x, b.min.y), Vec2::new(b.max.x, b.max.y))
        }
    }

    // ------------------------------------------------------------------
    // Fixtures
    // ------------------------------------------------------------------

    /// Axis aligned box from `min` to `max`, outward facing.
    pub fn box_mesh(min: Vec3, max: Vec3) -> Mesh {
        let v = vec![
            Vec3::new(min.x, min.y, min.z),
            Vec3::new(max.x, min.y, min.z),
            Vec3::new(max.x, max.y, min.z),
            Vec3::new(min.x, max.y, min.z),
            Vec3::new(min.x, min.y, max.z),
            Vec3::new(max.x, min.y, max.z),
            Vec3::new(max.x, max.y, max.z),
            Vec3::new(min.x, max.y, max.z),
        ];
        let t = vec![
            [0, 2, 1],
            [0, 3, 2], // bottom (normal -z)
            [4, 5, 6],
            [4, 6, 7], // top
            [0, 1, 5],
            [0, 5, 4], // front (y min)
            [1, 2, 6],
            [1, 6, 5], // right
            [2, 3, 7],
            [2, 7, 6], // back
            [3, 0, 4],
            [3, 4, 7], // left
        ];
        Mesh::new(v, t)
    }

    pub fn cube(size: f64) -> Mesh {
        Mesh::box_mesh(Vec3::ZERO, Vec3::new(size, size, size))
    }

    /// A closed cylinder with its base at z=0.
    pub fn cylinder(radius: f64, height: f64, segments: usize) -> Mesh {
        let n = segments.max(3);
        let mut v = Vec::with_capacity(n * 2 + 2);
        for i in 0..n {
            let a = i as f64 / n as f64 * std::f64::consts::TAU;
            v.push(Vec3::new(a.cos() * radius, a.sin() * radius, 0.0));
        }
        for i in 0..n {
            let a = i as f64 / n as f64 * std::f64::consts::TAU;
            v.push(Vec3::new(a.cos() * radius, a.sin() * radius, height));
        }
        let cb = v.len() as u32;
        v.push(Vec3::new(0.0, 0.0, 0.0));
        let ct = v.len() as u32;
        v.push(Vec3::new(0.0, 0.0, height));
        let mut t = Vec::new();
        for i in 0..n {
            let j = (i + 1) % n;
            let b0 = i as u32;
            let b1 = j as u32;
            let t0 = (n + i) as u32;
            let t1 = (n + j) as u32;
            t.push([b0, b1, t1]);
            t.push([b0, t1, t0]);
            t.push([cb, b1, b0]);
            t.push([ct, t0, t1]);
        }
        Mesh::new(v, t)
    }

    /// UV sphere centred at the origin.
    pub fn sphere(radius: f64, rings: usize, segments: usize) -> Mesh {
        let rings = rings.max(2);
        let n = segments.max(3);
        let mut v = Vec::new();
        let top = v.len() as u32;
        v.push(Vec3::new(0.0, 0.0, radius));
        for r in 1..rings {
            let phi = (r as f64 / rings as f64) * std::f64::consts::PI;
            let z = radius * phi.cos();
            let s = radius * phi.sin();
            for i in 0..n {
                let a = i as f64 / n as f64 * std::f64::consts::TAU;
                v.push(Vec3::new(a.cos() * s, a.sin() * s, z));
            }
        }
        let bottom = v.len() as u32;
        v.push(Vec3::new(0.0, 0.0, -radius));
        let mut t = Vec::new();
        // Top cap.
        for i in 0..n {
            let a = 1 + i as u32;
            let b = 1 + ((i + 1) % n) as u32;
            t.push([top, a, b]);
        }
        // Bands.
        for r in 0..(rings - 2) {
            let row0 = 1 + r * n;
            let row1 = 1 + (r + 1) * n;
            for i in 0..n {
                let j = (i + 1) % n;
                let a = (row0 + i) as u32;
                let b = (row0 + j) as u32;
                let c = (row1 + i) as u32;
                let d = (row1 + j) as u32;
                t.push([a, c, d]);
                t.push([a, d, b]);
            }
        }
        // Bottom cap.
        let last = 1 + (rings - 2) * n;
        for i in 0..n {
            let a = (last + i) as u32;
            let b = (last + ((i + 1) % n)) as u32;
            t.push([bottom, b, a]);
        }
        Mesh::new(v, t)
    }

    /// A torus in the XY plane centred at the origin.
    pub fn torus(major: f64, minor: f64, major_segments: usize, minor_segments: usize) -> Mesh {
        let m = major_segments.max(3);
        let n = minor_segments.max(3);
        let mut v = Vec::with_capacity(m * n);
        for i in 0..m {
            let u = i as f64 / m as f64 * std::f64::consts::TAU;
            for j in 0..n {
                let w = j as f64 / n as f64 * std::f64::consts::TAU;
                let r = major + minor * w.cos();
                v.push(Vec3::new(u.cos() * r, u.sin() * r, minor * w.sin()));
            }
        }
        let mut t = Vec::new();
        for i in 0..m {
            for j in 0..n {
                let a = (i * n + j) as u32;
                let b = (i * n + (j + 1) % n) as u32;
                let c = (((i + 1) % m) * n + j) as u32;
                let d = (((i + 1) % m) * n + (j + 1) % n) as u32;
                t.push([a, c, d]);
                t.push([a, d, b]);
            }
        }
        Mesh::new(v, t)
    }

    /// A square pyramid with base at z=0.
    pub fn pyramid(size: f64, height: f64) -> Mesh {
        let h = size * 0.5;
        let v = vec![
            Vec3::new(-h, -h, 0.0),
            Vec3::new(h, -h, 0.0),
            Vec3::new(h, h, 0.0),
            Vec3::new(-h, h, 0.0),
            Vec3::new(0.0, 0.0, height),
        ];
        let t = vec![
            [0, 2, 1],
            [0, 3, 2],
            [0, 1, 4],
            [1, 2, 4],
            [2, 3, 4],
            [3, 0, 4],
        ];
        Mesh::new(v, t)
    }

    /// A regular tetrahedron.
    pub fn tetrahedron(size: f64) -> Mesh {
        let s = size;
        let v = vec![
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(s, 0.0, 0.0),
            Vec3::new(s * 0.5, s * 0.866_025_403_784_438_6, 0.0),
            Vec3::new(
                s * 0.5,
                s * 0.288_675_134_594_812_9,
                s * 0.816_496_580_928_374_8,
            ),
        ];
        let t = vec![[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]];
        Mesh::new(v, t)
    }

    /// An open box (top face missing), useful for repair tests.
    pub fn open_box(size: f64) -> Mesh {
        let mut m = Mesh::cube(size);
        m.triangles.truncate(10);
        m
    }

    /// A plane grid as a closed thin slab, used for bridge tests.
    pub fn slab(min: Vec3, max: Vec3) -> Mesh {
        Mesh::box_mesh(min, max)
    }
}

/// Incremental indexed mesh builder that welds vertices on insertion.
///
/// Used by the STL loaders to avoid materialising a triangle soup. Welding
/// uses a spatial hash with a 3x3x3 neighbour search around each rounded cell,
/// matching [`Mesh::weld`] within [`WELD_EPS`].
pub struct MeshBuilder {
    mesh: Mesh,
    map: HashMap<(i64, i64, i64), Vec<u32>>,
    cell: f64,
    pub skipped_degenerate: usize,
    pub duplicate_vertices: usize,
}

impl Default for MeshBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl MeshBuilder {
    pub fn new() -> Self {
        MeshBuilder {
            mesh: Mesh::default(),
            map: HashMap::new(),
            cell: (WELD_EPS * 2.0).max(1e-9),
            skipped_degenerate: 0,
            duplicate_vertices: 0,
        }
    }

    pub fn with_capacity(vertices: usize, triangles: usize) -> Self {
        MeshBuilder {
            mesh: Mesh {
                vertices: Vec::with_capacity(vertices),
                triangles: Vec::with_capacity(triangles),
            },
            map: HashMap::with_capacity(vertices),
            cell: (WELD_EPS * 2.0).max(1e-9),
            skipped_degenerate: 0,
            duplicate_vertices: 0,
        }
    }

    pub fn add_vertex(&mut self, p: Vec3) -> u32 {
        if !p.is_finite() {
            return u32::MAX;
        }
        let k = (
            (p.x / self.cell).round() as i64,
            (p.y / self.cell).round() as i64,
            (p.z / self.cell).round() as i64,
        );
        let mut found = None;
        'search: for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    if let Some(list) = self.map.get(&(k.0 + dx, k.1 + dy, k.2 + dz)) {
                        for &id in list {
                            if self.mesh.vertices[id as usize].distance(p) <= WELD_EPS {
                                found = Some(id);
                                break 'search;
                            }
                        }
                    }
                }
            }
        }
        match found {
            Some(id) => {
                self.duplicate_vertices += 1;
                id
            }
            None => {
                let id = self.mesh.vertices.len() as u32;
                self.mesh.vertices.push(p);
                self.map.entry(k).or_default().push(id);
                id
            }
        }
    }

    /// Add a triangle from three positions. Degenerate triangles are counted
    /// and skipped. Returns the triangle index if it was added.
    pub fn add_triangle(&mut self, p: [Vec3; 3]) -> Option<usize> {
        if !p.iter().all(|v| v.is_finite()) {
            return None;
        }
        let a = self.add_vertex(p[0]);
        let b = self.add_vertex(p[1]);
        let c = self.add_vertex(p[2]);
        if a == b || b == c || a == c {
            self.skipped_degenerate += 1;
            return None;
        }
        let cross = (p[1] - p[0]).cross(p[2] - p[0]);
        if cross.length() <= 1e-16 {
            self.skipped_degenerate += 1;
            return None;
        }
        let idx = self.mesh.triangles.len();
        self.mesh.triangles.push([a, b, c]);
        Some(idx)
    }

    pub fn vertex_count(&self) -> usize {
        self.mesh.vertices.len()
    }

    pub fn triangle_count(&self) -> usize {
        self.mesh.triangles.len()
    }

    pub fn finish(self) -> Mesh {
        self.mesh
    }
}

/// Find directed boundary loops (half-edges used once).
///
/// The returned loops are ordered head-to-tail. Loops that cannot be closed
/// are omitted. This is deterministic: loops are emitted in the order their
/// smallest vertex index appears.
pub fn boundary_loops(mesh: &Mesh) -> Vec<Vec<u32>> {
    let edges = mesh.boundary_edges();
    let mut out_index: HashMap<u32, Vec<u32>> = HashMap::new();
    for &(a, b) in &edges {
        out_index.entry(a).or_default().push(b);
    }
    for list in out_index.values_mut() {
        list.sort_unstable();
    }
    let mut used: Vec<bool> = vec![false; edges.len()];
    let mut loops = Vec::new();
    // Index boundary edges for O(1) marking.
    let mut starts: Vec<usize> = (0..edges.len()).collect();
    starts.sort_by_key(|&i| (edges[i].0, edges[i].1));
    for i in 0..edges.len() {
        if used[i] {
            continue;
        }
        let mut loop_pts = vec![edges[i].0];
        let mut cur = edges[i].1;
        used[i] = true;
        let mut guard = 0;
        while cur != loop_pts[0] && guard <= edges.len() {
            guard += 1;
            loop_pts.push(cur);
            let mut next = None;
            if let Some(cands) = out_index.get(&cur) {
                for &b in cands {
                    if let Ok(pos) =
                        starts.binary_search_by_key(&(cur, b), |&e| (edges[e].0, edges[e].1))
                    {
                        let e = starts[pos];
                        if !used[e] {
                            next = Some((e, b));
                            break;
                        }
                    }
                }
            }
            match next {
                Some((e, b)) => {
                    used[e] = true;
                    cur = b;
                }
                None => break,
            }
        }
        if cur == loop_pts[0] && loop_pts.len() >= 3 {
            loops.push(loop_pts);
        }
    }
    loops.sort_by_key(|l| l[0]);
    loops
}

/// Area of a 3D polygon projected onto the XY plane (signed).
pub fn projected_area_xy(points: &[Vec3]) -> f64 {
    let xy: Vec<Vec2> = points.iter().map(|p| p.xy()).collect();
    poly::signed_area(&xy)
}

/// Newell normal of a 3D polygon.
pub fn polygon_normal(points: &[Vec3]) -> Vec3 {
    let mut n = Vec3::ZERO;
    if points.len() < 3 {
        return n;
    }
    let mut prev = points[points.len() - 1];
    for &p in points {
        n.x += (prev.y - p.y) * (prev.z + p.z);
        n.y += (prev.z - p.z) * (prev.x + p.x);
        n.z += (prev.x - p.x) * (prev.y + p.y);
        prev = p;
    }
    n.normalized()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cube_volume_and_topology() {
        let m = Mesh::cube(10.0);
        assert_eq!(m.triangle_count(), 12);
        assert_eq!(m.vertex_count(), 8);
        assert!((m.volume() - 1000.0).abs() < 1e-9);
        assert!((m.surface_area() - 600.0).abs() < 1e-9);
        assert!(m.is_watertight());
        assert!(m.is_manifold());
        assert!(m.boundary_edges().is_empty());
        assert_eq!(m.bounds().size(), Vec3::new(10.0, 10.0, 10.0));
        m.validate().unwrap();
    }

    #[test]
    fn box_volume() {
        let m = Mesh::box_mesh(Vec3::new(-1.0, -2.0, -3.0), Vec3::new(4.0, 5.0, 6.0));
        assert!((m.volume() - 5.0 * 7.0 * 9.0).abs() < 1e-9);
        assert!(m.is_watertight());
    }

    #[test]
    fn cylinder_and_sphere_closed() {
        let c = Mesh::cylinder(5.0, 10.0, 32);
        assert!(c.is_watertight(), "cylinder not closed");
        let expected = std::f64::consts::PI * 25.0 * 10.0;
        // Faceted approximation is slightly smaller.
        assert!((c.volume() - expected).abs() / expected < 0.01);
        let s = Mesh::sphere(10.0, 48, 64);
        assert!(s.is_watertight(), "sphere not closed");
        let expected = 4.0 / 3.0 * std::f64::consts::PI * 1000.0;
        assert!((s.volume() - expected).abs() / expected < 0.01);
    }

    #[test]
    fn torus_and_pyramid_closed() {
        let t = Mesh::torus(10.0, 3.0, 48, 24);
        assert!(t.is_watertight(), "torus not closed");
        let expected = 2.0 * std::f64::consts::PI * 10.0 * std::f64::consts::PI * 9.0;
        assert!((t.volume() - expected).abs() / expected < 0.05);
        let p = Mesh::pyramid(10.0, 10.0);
        assert!(p.is_watertight());
        assert!((p.volume() - 1000.0 / 3.0).abs() < 1e-9);
        let te = Mesh::tetrahedron(10.0);
        assert!(te.is_watertight());
        assert!(te.volume() > 100.0);
    }

    #[test]
    fn open_box_has_boundary() {
        let m = Mesh::open_box(10.0);
        assert!(!m.is_watertight());
        let loops = boundary_loops(&m);
        assert_eq!(loops.len(), 1);
        assert_eq!(loops[0].len(), 4);
        assert_eq!(m.boundary_edges().len(), 4);
    }

    #[test]
    fn from_soup_welds() {
        let cube = Mesh::cube(1.0);
        let mut soup = Vec::new();
        for t in &cube.triangles {
            for &id in t {
                soup.push(cube.vertices[id as usize]);
            }
        }
        let m = Mesh::from_soup(&soup);
        assert_eq!(m.vertex_count(), 8);
        assert_eq!(m.triangle_count(), 12);
        let mut m2 = m.clone();
        assert_eq!(m2.weld(1e-9), 0);
        assert!(m2.is_watertight());
    }

    #[test]
    fn weld_merges_duplicates() {
        let mut m = Mesh::cube(10.0);
        m.vertices.push(m.vertices[0]);
        let n = m.vertex_count();
        m.triangles.push([(n - 1) as u32, 1, 2]);
        let removed = m.weld(1e-6);
        assert!(removed > 0);
        assert!(m.vertex_count() < n);
    }

    #[test]
    fn transform_and_compact() {
        let mut m = Mesh::cube(2.0);
        m.translate(Vec3::new(1.0, 0.0, 0.0));
        m.scale(Vec3::new(2.0, 1.0, 1.0));
        m.rotate_z(std::f64::consts::FRAC_PI_2);
        assert!((m.volume() - 16.0).abs() < 1e-9);
        m.vertices.push(Vec3::new(100.0, 100.0, 100.0));
        assert_eq!(m.compact(), 1);
        assert_eq!(m.vertex_count(), 8);
    }

    #[test]
    fn axis_rotations_preserve_volume() {
        for (name, mut m) in [
            (
                "x",
                Mesh::box_mesh(Vec3::new(0.0, 0.0, 0.0), Vec3::new(20.0, 4.0, 8.0)),
            ),
            (
                "y",
                Mesh::box_mesh(Vec3::new(0.0, 0.0, 0.0), Vec3::new(20.0, 4.0, 8.0)),
            ),
            (
                "z",
                Mesh::box_mesh(Vec3::new(0.0, 0.0, 0.0), Vec3::new(20.0, 4.0, 8.0)),
            ),
        ] {
            let v = m.volume();
            match name {
                "x" => m.rotate_x(std::f64::consts::FRAC_PI_2),
                "y" => m.rotate_y(std::f64::consts::FRAC_PI_2),
                _ => m.rotate_z(std::f64::consts::FRAC_PI_2),
            }
            assert!(m.is_watertight(), "{name}");
            assert!((m.volume() - v).abs() < 1e-6, "{name}");
            let size = m.bounds().size();
            let expected: Vec3 = match name {
                "x" => Vec3::new(20.0, 8.0, 4.0),
                "y" => Vec3::new(8.0, 4.0, 20.0),
                _ => Vec3::new(4.0, 20.0, 8.0),
            };
            assert!(size.approx_eq(expected, 1e-9), "{name}: {size:?}");
        }
    }

    #[test]
    fn uniform_scale_scales_volume() {
        let mut m = Mesh::cube(10.0);
        m.scale_uniform(2.0);
        assert!((m.volume() - 8000.0).abs() < 1e-6);
        assert_eq!(m.bounds().size(), Vec3::new(20.0, 20.0, 20.0));
        m.scale_uniform(0.5);
        assert!((m.volume() - 1000.0).abs() < 1e-6);
        m.scale_uniform(0.0);
        m.scale_uniform(-1.0);
        m.scale_uniform(f64::NAN);
        assert!((m.volume() - 1000.0).abs() < 1e-6);
    }

    #[test]
    fn valley_edges() {
        let mut m = Mesh::cube(1.0);
        let t = m.triangles[0];
        m.triangles.push(t);
        assert!(!m.is_manifold());
        assert!(!m.non_manifold_edges().is_empty());
    }

    #[test]
    fn normals_point_outward() {
        let m = Mesh::cube(1.0);
        for i in 0..m.triangle_count() {
            let t = m.triangle(i).unwrap();
            let n = m.face_normal(i).unwrap();
            let c = (t[0] + t[1] + t[2]) / 3.0 - m.bounds().center();
            assert!(n.dot(c) > 0.0, "triangle {i} points inward");
        }
    }

    #[test]
    fn boundary_loop_ordering() {
        let m = Mesh::open_box(2.0);
        let loops = boundary_loops(&m);
        for l in &loops {
            for w in l.windows(2) {
                assert_ne!(w[0], w[1]);
            }
            assert!(l.len() >= 3);
        }
    }

    #[test]
    fn newell_normal_of_xy_square() {
        let pts = vec![
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(1.0, 1.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        ];
        let n = polygon_normal(&pts);
        assert!((n.z - 1.0).abs() < 1e-9);
        assert!((projected_area_xy(&pts) - 1.0).abs() < 1e-9);
    }
}
