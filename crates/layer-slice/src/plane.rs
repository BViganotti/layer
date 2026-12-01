//! Triangle/plane intersection and layer planning.
//!
//! Layers are sampled at their mid-height. For a closed mesh this makes the
//! slice-area integral a midpoint quadrature of the volume, which is exact for
//! prisms and cones. The printed Z for a layer is its top boundary; the sampled
//! contour is at the midpoint.

use crate::contour::{self, Contour};
use layer_geom::vec::{Vec2, Vec3};
use layer_geom::Aabb;
use layer_mesh::Mesh;

/// One undirected cross-section segment on a plane.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Segment {
    pub a: Vec2,
    pub b: Vec2,
}

impl Segment {
    pub fn length(&self) -> f64 {
        self.a.distance(self.b)
    }
}

/// Slicing parameters.
#[derive(Debug, Clone, Copy)]
pub struct SliceParams {
    pub layer_height: f64,
    pub first_layer_height: f64,
    pub max_layers: usize,
    /// Endpoint welding tolerance for stitching.
    pub tolerance: f64,
    /// Contours smaller than this area (mm^2) are discarded.
    pub min_contour_area: f64,
}

impl Default for SliceParams {
    fn default() -> Self {
        SliceParams {
            layer_height: 0.2,
            first_layer_height: 0.2,
            max_layers: 20_000,
            tolerance: 1e-6,
            min_contour_area: 1e-6,
        }
    }
}

/// Slicing failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SliceError {
    EmptyMesh,
    InvalidHeight,
    NonFiniteGeometry,
    TooManyLayers(usize),
    NoLayers,
}

impl std::fmt::Display for SliceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SliceError::EmptyMesh => write!(f, "mesh has no triangles"),
            SliceError::InvalidHeight => write!(f, "layer height must be finite and positive"),
            SliceError::NonFiniteGeometry => write!(f, "mesh bounds are not finite"),
            SliceError::TooManyLayers(n) => {
                write!(f, "layer count exceeds limit ({n} requested)")
            }
            SliceError::NoLayers => write!(f, "mesh has no height to slice"),
        }
    }
}

impl std::error::Error for SliceError {}

/// A closed 2D contour with nesting depth. Even depth boundaries are solid
/// exteriors (CCW); odd depth boundaries are holes (CW).
#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    pub index: usize,
    /// Sample height (layer midpoint).
    pub z: f64,
    pub z_bottom: f64,
    pub z_top: f64,
    pub contours: Vec<Contour>,
}

impl Layer {
    /// Material area of the cross-section in mm^2. Holes subtract.
    pub fn area(&self) -> f64 {
        self.contours.iter().map(|c| c.signed_area()).sum()
    }

    pub fn has_geometry(&self) -> bool {
        !self.contours.is_empty()
    }

    pub fn holes(&self) -> impl Iterator<Item = &Contour> {
        self.contours.iter().filter(|c| c.is_hole())
    }

    pub fn outer(&self) -> impl Iterator<Item = &Contour> {
        self.contours.iter().filter(|c| !c.is_hole())
    }

    pub fn perimeter(&self) -> f64 {
        self.contours.iter().map(|c| c.perimeter).sum()
    }

    pub fn bounds(&self) -> Option<(Vec2, Vec2)> {
        let mut it = self.contours.iter();
        let first = it.next()?;
        let (mut lo, mut hi) = first.bounds;
        for c in it {
            lo = lo.min(c.bounds.0);
            hi = hi.max(c.bounds.1);
        }
        Some((lo, hi))
    }

    pub fn contains_point(&self, p: Vec2) -> bool {
        let polys: Vec<&[Vec2]> = self.contours.iter().map(|c| c.points.as_slice()).collect();
        let mut w = 0;
        for poly in polys {
            w += layer_geom::poly::winding_number(p, poly);
        }
        w != 0
    }
}

/// The complete sliced model.
#[derive(Debug, Clone, PartialEq)]
pub struct SlicedModel {
    pub layers: Vec<Layer>,
    pub layer_height: f64,
    pub first_layer_height: f64,
    pub bounds: Aabb,
    pub open_chains: usize,
    pub dropped_contours: usize,
}

impl SlicedModel {
    /// Volume estimated from slice areas and layer thicknesses.
    pub fn volume(&self) -> f64 {
        self.layers
            .iter()
            .map(|l| l.area() * (l.z_top - l.z_bottom))
            .sum()
    }

    pub fn total_area(&self) -> f64 {
        self.layers.iter().map(|l| l.area()).sum()
    }

    pub fn layer_count(&self) -> usize {
        self.layers.len()
    }

    pub fn height(&self) -> f64 {
        self.layers.last().map(|l| l.z_top).unwrap_or(0.0)
            - self.layers.first().map(|l| l.z_bottom).unwrap_or(0.0)
    }

    pub fn layer_at_height(&self, z: f64) -> Option<&Layer> {
        self.layers.iter().find(|l| z >= l.z_bottom && z <= l.z_top)
    }
}

/// Intersect one triangle with the horizontal plane at `z`.
///
/// Vertices exactly on the plane are classified as "above". This makes the
/// crossing rule total: a triangle with all vertices on the plane contributes
/// nothing, and a triangle touching the plane at a single vertex contributes
/// a degenerate segment which is discarded.
pub fn triangle_plane_segment(a: Vec3, b: Vec3, c: Vec3, z: f64) -> Option<Segment> {
    let da = a.z - z;
    let db = b.z - z;
    let dc = c.z - z;
    let below = |d: f64| d < 0.0;
    let mut pts: Vec<Vec2> = Vec::with_capacity(3);
    let edges = [(a, da, b, db), (b, db, c, dc), (c, dc, a, da)];
    for (p, dp, q, dq) in edges {
        if below(dp) != below(dq) {
            let denom = dp - dq;
            if denom.abs() < 1e-30 {
                continue;
            }
            let t = (dp / denom).clamp(0.0, 1.0);
            let x = p.x + (q.x - p.x) * t;
            let y = p.y + (q.y - p.y) * t;
            if x.is_finite() && y.is_finite() {
                let pt = Vec2::new(x, y);
                if !pts.iter().any(|&e| e.approx_eq(pt, 1e-9)) {
                    pts.push(pt);
                }
            }
        }
    }
    if pts.len() == 2 {
        let mut seg = Segment {
            a: pts[0],
            b: pts[1],
        };
        if seg.length() > 1e-12 {
            // Direct the segment so solid material is on its left. The
            // cross-section direction is the plane normal crossed with the
            // triangle normal, which is (-ny, nx) for a +Z plane.
            let n = (b - a).cross(c - a);
            let d = Vec2::new(-n.y, n.x);
            if d.length_sq() > 1e-24 && (seg.b - seg.a).dot(d) < 0.0 {
                std::mem::swap(&mut seg.a, &mut seg.b);
            }
            return Some(seg);
        }
    }
    None
}

/// Naive plane split used by tests and single-plane previews.
pub fn slice_plane(mesh: &Mesh, z: f64) -> Vec<Segment> {
    let mut out = Vec::new();
    if !z.is_finite() {
        return out;
    }
    for t in &mesh.triangles {
        let a = mesh.vertices[t[0] as usize];
        let b = mesh.vertices[t[1] as usize];
        let c = mesh.vertices[t[2] as usize];
        if let Some(s) = triangle_plane_segment(a, b, c, z) {
            out.push(s);
        }
    }
    out
}

/// Turn a raw segment soup into oriented, nested contours.
pub fn build_contours(
    segments: &[Segment],
    tolerance: f64,
    min_area: f64,
) -> (Vec<Contour>, usize, usize) {
    let stitched = contour::stitch(segments, tolerance);
    let contours = contour::make_contours(&stitched.loops, min_area);
    let dropped = stitched.loops.len().saturating_sub(contours.len());
    (contours, stitched.open_chains, dropped)
}

/// Plan layer boundaries from a height range.
pub fn plan_layers(
    z_min: f64,
    z_max: f64,
    first_height: f64,
    layer_height: f64,
    max_layers: usize,
) -> Result<Vec<(f64, f64)>, SliceError> {
    if !z_min.is_finite() || !z_max.is_finite() {
        return Err(SliceError::NonFiniteGeometry);
    }
    if !layer_height.is_finite() || layer_height <= 0.0 || !first_height.is_finite() {
        return Err(SliceError::InvalidHeight);
    }
    if first_height <= 0.0 {
        return Err(SliceError::InvalidHeight);
    }
    if z_max - z_min <= 1e-9 {
        return Err(SliceError::NoLayers);
    }
    let mut out = Vec::new();
    let mut z0 = z_min;
    let mut i = 0usize;
    while z0 < z_max - 1e-9 {
        if i >= max_layers {
            return Err(SliceError::TooManyLayers(max_layers));
        }
        let h = if i == 0 { first_height } else { layer_height };
        let z1 = (z0 + h).min(z_max);
        out.push((z0, z1));
        z0 = z1;
        i += 1;
    }
    if out.is_empty() {
        return Err(SliceError::NoLayers);
    }
    Ok(out)
}

/// Slice a mesh into layers.
pub fn slice_mesh(mesh: &Mesh, params: SliceParams) -> Result<SlicedModel, SliceError> {
    if mesh.triangles.is_empty() {
        return Err(SliceError::EmptyMesh);
    }
    let bounds = mesh.bounds();
    if bounds.is_empty() {
        return Err(SliceError::EmptyMesh);
    }
    if !bounds.min.is_finite() || !bounds.max.is_finite() {
        return Err(SliceError::NonFiniteGeometry);
    }
    let plans = plan_layers(
        bounds.min.z,
        bounds.max.z,
        params.first_layer_height,
        params.layer_height,
        params.max_layers,
    )?;

    // Sort triangle ids by minimum z once, then sweep an active set as planes
    // rise. Each triangle is tested once per layer it overlaps.
    let n = mesh.triangles.len();
    let mut tri_min = Vec::with_capacity(n);
    let mut tri_max = Vec::with_capacity(n);
    for t in &mesh.triangles {
        let za = mesh.vertices[t[0] as usize].z;
        let zb = mesh.vertices[t[1] as usize].z;
        let zc = mesh.vertices[t[2] as usize].z;
        let lo = za.min(zb).min(zc);
        let hi = za.max(zb).max(zc);
        if !lo.is_finite() || !hi.is_finite() {
            return Err(SliceError::NonFiniteGeometry);
        }
        tri_min.push(lo);
        tri_max.push(hi);
    }
    let mut order: Vec<u32> = (0..n as u32).collect();
    order.sort_by(|&a, &b| {
        tri_min[a as usize]
            .total_cmp(&tri_min[b as usize])
            .then(a.cmp(&b))
    });

    let mut layers = Vec::with_capacity(plans.len());
    let mut active: Vec<u32> = Vec::new();
    let mut cursor = 0usize;
    let mut open_chains = 0;
    let mut dropped_contours = 0;

    for (index, (z_bottom, z_top)) in plans.iter().copied().enumerate() {
        let z = (z_bottom + z_top) * 0.5;
        while cursor < order.len() && tri_min[order[cursor] as usize] <= z {
            active.push(order[cursor]);
            cursor += 1;
        }
        active.retain(|&t| tri_max[t as usize] >= z - 1e-12);
        let mut segments = Vec::new();
        for &t in &active {
            let tri = mesh.triangles[t as usize];
            let a = mesh.vertices[tri[0] as usize];
            let b = mesh.vertices[tri[1] as usize];
            let c = mesh.vertices[tri[2] as usize];
            if let Some(s) = triangle_plane_segment(a, b, c, z) {
                segments.push(s);
            }
        }
        let (contours, open, dropped) =
            build_contours(&segments, params.tolerance, params.min_contour_area);
        open_chains += open;
        dropped_contours += dropped;
        // Resolve any self-intersections introduced by coincident geometry or
        // numerical stitching. The zero offset only cleans; it does not move
        // the boundary.
        let contours = if contours.is_empty() {
            contours
        } else {
            let opts = crate::offset::OffsetOptions {
                tolerance: params.tolerance.max(1e-8),
                min_area: params.min_contour_area,
                ..Default::default()
            };
            let cleaned = crate::offset::clean_contours(&contours, &opts);
            dropped_contours += contours.len().saturating_sub(cleaned.contours.len());
            cleaned.contours
        };
        layers.push(Layer {
            index,
            z,
            z_bottom,
            z_top,
            contours,
        });
    }

    Ok(SlicedModel {
        layers,
        layer_height: params.layer_height,
        first_layer_height: params.first_layer_height,
        bounds,
        open_chains,
        dropped_contours,
    })
}

/// Convenience: slice with a uniform layer height.
pub fn slice_uniform(mesh: &Mesh, layer_height: f64) -> Result<SlicedModel, SliceError> {
    slice_mesh(
        mesh,
        SliceParams {
            layer_height,
            first_layer_height: layer_height,
            ..Default::default()
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube_z() -> Mesh {
        Mesh::box_mesh(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 10.0))
    }

    #[test]
    fn segment_of_crossing_triangle() {
        let a = Vec3::new(0.0, 0.0, 0.0);
        let b = Vec3::new(10.0, 0.0, 10.0);
        let c = Vec3::new(0.0, 10.0, 0.0);
        let s = triangle_plane_segment(a, b, c, 5.0).unwrap();
        let pts = [s.a, s.b];
        assert!(pts.iter().any(|p| p.approx_eq(Vec2::new(5.0, 0.0), 1e-9)));
        assert!(pts.iter().any(|p| p.approx_eq(Vec2::new(5.0, 5.0), 1e-9)));
    }

    #[test]
    fn plane_touch_and_coplanar_are_degenerate() {
        let a = Vec3::new(0.0, 0.0, 5.0);
        let b = Vec3::new(10.0, 0.0, 0.0);
        let c = Vec3::new(0.0, 10.0, 0.0);
        assert!(triangle_plane_segment(a, b, c, 5.0).is_none());
        let a = Vec3::new(0.0, 0.0, 5.0);
        let b = Vec3::new(10.0, 0.0, 5.0);
        let c = Vec3::new(0.0, 10.0, 5.0);
        assert!(triangle_plane_segment(a, b, c, 5.0).is_none());
    }

    #[test]
    fn cube_slice_is_square() {
        let m = cube_z();
        let segs = slice_plane(&m, 5.0);
        assert_eq!(segs.len(), 8);
        let (contours, open, _) = build_contours(&segs, 1e-6, 1e-6);
        assert_eq!(open, 0);
        assert_eq!(contours.len(), 1);
        assert!((contours[0].area - 100.0).abs() < 1e-9);
        assert!(!contours[0].is_hole());
        assert_eq!(contours[0].points.len(), 4);
    }

    #[test]
    fn cube_layers_and_volume() {
        let m = cube_z();
        let model = slice_uniform(&m, 0.5).unwrap();
        assert_eq!(model.layer_count(), 20);
        assert!((model.volume() - 1000.0).abs() < 1e-6, "{}", model.volume());
        assert_eq!(model.open_chains, 0);
        assert!(model.layers.iter().all(|l| !l.contours.is_empty()));
    }

    #[test]
    fn layer_midpoint_sampling() {
        let m = cube_z();
        let model = slice_uniform(&m, 2.5).unwrap();
        assert_eq!(model.layer_count(), 4);
        let zs: Vec<f64> = model.layers.iter().map(|l| l.z).collect();
        assert_eq!(zs, vec![1.25, 3.75, 6.25, 8.75]);
        assert!((model.volume() - 1000.0).abs() < 1e-9);
    }

    #[test]
    fn holes_are_detected() {
        let m = Mesh::torus(10.0, 3.0, 48, 24);
        let segs = slice_plane(&m, 0.0);
        let (contours, open, _) = build_contours(&segs, 1e-6, 1e-6);
        assert_eq!(open, 0);
        assert_eq!(contours.len(), 2, "{contours:?}");
        assert_eq!(contours.iter().filter(|c| c.is_hole()).count(), 1);
        let area: f64 = contours.iter().map(|c| c.signed_area()).sum();
        let expected = std::f64::consts::PI * (13.0 * 13.0 - 7.0 * 7.0);
        assert!((area - expected).abs() / expected < 0.02);
    }

    #[test]
    fn plan_layers_handles_first_height() {
        let plans = plan_layers(0.0, 1.0, 0.3, 0.2, 100).unwrap();
        assert_eq!(plans.len(), 5);
        assert!((plans[0].1 - 0.3).abs() < 1e-12);
        assert!((plans[1].1 - 0.5).abs() < 1e-12);
        assert!((plans[4].1 - 1.0).abs() < 1e-12);
        // Last layer is clamped to the top.
        assert!((plans[4].0 - 0.9).abs() < 1e-12);
    }

    #[test]
    fn plan_layers_rejects_bad_input() {
        assert_eq!(
            plan_layers(0.0, 1.0, 0.0, 0.2, 10),
            Err(SliceError::InvalidHeight)
        );
        assert_eq!(
            plan_layers(0.0, 1.0, 0.2, -1.0, 10),
            Err(SliceError::InvalidHeight)
        );
        assert_eq!(
            plan_layers(0.0, 0.0, 0.2, 0.2, 10),
            Err(SliceError::NoLayers)
        );
        assert_eq!(
            plan_layers(0.0, 10.0, 0.2, 0.2, 3),
            Err(SliceError::TooManyLayers(3))
        );
    }

    #[test]
    fn layer_area_subtracts_holes() {
        let loops = vec![
            vec![
                Vec2::new(0.0, 0.0),
                Vec2::new(20.0, 0.0),
                Vec2::new(20.0, 20.0),
                Vec2::new(0.0, 20.0),
            ],
            vec![
                Vec2::new(5.0, 5.0),
                Vec2::new(15.0, 5.0),
                Vec2::new(15.0, 15.0),
                Vec2::new(5.0, 15.0),
            ],
        ];
        let contours = crate::contour::make_contours(&loops, 1e-9);
        let layer = Layer {
            index: 0,
            z: 0.1,
            z_bottom: 0.0,
            z_top: 0.2,
            contours,
        };
        assert!((layer.area() - 300.0).abs() < 1e-9);
        assert!(layer.contains_point(Vec2::new(2.0, 10.0)));
        assert!(!layer.contains_point(Vec2::new(10.0, 10.0)));
    }

    #[test]
    fn empty_and_flat_meshes() {
        assert_eq!(
            slice_mesh(&Mesh::default(), SliceParams::default()),
            Err(SliceError::EmptyMesh)
        );
    }

    #[test]
    fn volume_of_sphere_close() {
        let m = Mesh::sphere(10.0, 40, 48);
        let model = slice_uniform(&m, 0.5).unwrap();
        let expected = 4.0 / 3.0 * std::f64::consts::PI * 1000.0;
        let err = (model.volume() - expected).abs() / expected;
        assert!(
            err < 0.01,
            "volume {} vs {} err {}",
            model.volume(),
            expected,
            err
        );
        assert_eq!(model.open_chains, 0);
    }
}
