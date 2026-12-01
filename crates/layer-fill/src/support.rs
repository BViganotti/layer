//! Overhang detection, supports and bridges.
//!
//! Overhangs are triangles whose outward normal points down far enough. A
//! downward triangle is classified as a bridge when the layer immediately
//! below has material on both sides of the span. Bridges get straight anchored
//! paths; everything else gets a vertical support column down to the bed,
//! clipped against the part at every layer.
//!
//! Support columns are deliberately simple: they are unions of projected
//! overhang footprints, expanded by a margin, filled with sparse lines. They
//! do not perform boolean subtraction of the part; instead support paths are
//! clipped out wherever the part occupies the same layer. This never prints
//! support through the part and keeps the implementation bounded.

use layer_geom::poly;
use layer_geom::vec::{Vec2, Vec3};
use layer_mesh::Mesh;
use layer_slice::contour::Contour;
use layer_slice::offset::{offset_contours, resolve_region, OffsetOptions};
use layer_slice::{Layer, SlicedModel};
use std::collections::HashMap;

/// Overhang classification settings.
#[derive(Debug, Clone, Copy)]
pub struct OverhangParams {
    /// Maximum angle, in degrees, between the downward face normal and
    /// straight down for the face to need support. Typical values: 45 to 60.
    pub max_angle_deg: f64,
    /// Faces smaller than this area (mm^2) are ignored.
    pub min_area: f64,
    /// Faces this close to the bed are considered bed-supported.
    pub bed_epsilon: f64,
}

impl Default for OverhangParams {
    fn default() -> Self {
        OverhangParams {
            max_angle_deg: 45.0,
            min_area: 0.05,
            bed_epsilon: 1e-4,
        }
    }
}

/// A single downward facing triangle.
#[derive(Debug, Clone, PartialEq)]
pub struct OverhangFacet {
    pub triangle: usize,
    pub area: f64,
    pub normal: Vec3,
    pub centroid: Vec3,
    pub lowest_z: f64,
    pub projected: [Vec2; 3],
    pub bridge: bool,
}

impl OverhangFacet {
    pub fn projected_area(&self) -> f64 {
        poly::polygon_area(&self.projected)
    }
}

/// Detect overhanging triangles in a mesh.
pub fn detect_overhangs(mesh: &Mesh, params: OverhangParams) -> Vec<OverhangFacet> {
    let cos_limit = params.max_angle_deg.to_radians().cos();
    let mut out = Vec::new();
    for i in 0..mesh.triangles.len() {
        let Some([a, b, c]) = mesh.triangle(i) else {
            continue;
        };
        let area = (b - a).cross(c - a).length() * 0.5;
        if area < params.min_area || !area.is_finite() {
            continue;
        }
        let Some(n) = mesh.face_normal(i) else {
            continue;
        };
        if n.z > -cos_limit + 1e-12 {
            continue;
        }
        let lowest_z = a.z.min(b.z).min(c.z);
        if lowest_z <= params.bed_epsilon {
            continue;
        }
        let projected = [a.xy(), b.xy(), c.xy()];
        if poly::polygon_area(&projected.to_vec()) < 1e-12 {
            continue;
        }
        out.push(OverhangFacet {
            triangle: i,
            area,
            normal: n,
            centroid: (a + b + c) / 3.0,
            lowest_z,
            projected,
            bridge: false,
        });
    }
    out.sort_by(|a, b| a.triangle.cmp(&b.triangle));
    out
}

/// Support generation settings.
#[derive(Debug, Clone, Copy)]
pub struct SupportParams {
    pub enabled: bool,
    pub overhang: OverhangParams,
    /// Sparse support line density.
    pub density: f64,
    pub line_width: f64,
    /// XY expansion of the support column around the overhang footprint.
    pub margin: f64,
    /// Vertical clearance under the overhang.
    pub z_clearance: f64,
    /// Longest bridge that may be printed without support.
    pub max_bridge_span: f64,
    /// Shortest gap considered a bridge.
    pub min_bridge_span: f64,
    /// Horizontal clearance from part walls.
    pub x_clearance: f64,
    pub max_paths_per_layer: usize,
}

impl Default for SupportParams {
    fn default() -> Self {
        SupportParams {
            enabled: true,
            overhang: OverhangParams::default(),
            density: 0.15,
            line_width: 0.45,
            margin: 0.4,
            z_clearance: 0.2,
            max_bridge_span: 40.0,
            min_bridge_span: 1.0,
            x_clearance: 0.4,
            max_paths_per_layer: 20_000,
        }
    }
}

/// A set of support paths for one layer.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SupportLayer {
    pub layer_index: usize,
    pub paths: Vec<Vec<Vec2>>,
    pub length: f64,
}

/// A bridge path printed on a layer.
#[derive(Debug, Clone, PartialEq)]
pub struct BridgePath {
    pub layer_index: usize,
    pub points: Vec<Vec2>,
    /// Anchors found on both sides of the span.
    pub left_anchor: Vec2,
    pub right_anchor: Vec2,
}

/// The generated support and bridge plan.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SupportPlan {
    pub layers: Vec<SupportLayer>,
    pub bridges: Vec<BridgePath>,
    pub facets: Vec<OverhangFacet>,
    pub support_length: f64,
    pub support_volume: f64,
    pub warnings: Vec<String>,
}

impl SupportPlan {
    pub fn supports_enabled(&self) -> bool {
        !self.layers.is_empty() || !self.bridges.is_empty()
    }

    pub fn paths_on(&self, layer_index: usize) -> &[Vec<Vec2>] {
        self.layers
            .iter()
            .find(|l| l.layer_index == layer_index)
            .map(|l| l.paths.as_slice())
            .unwrap_or(&[])
    }
}

/// Return the last layer whose top is at or below `z`, if any.
fn layer_below(model: &SlicedModel, z: f64) -> Option<usize> {
    let mut best = None;
    for (i, l) in model.layers.iter().enumerate() {
        if l.z_top <= z + 1e-6 {
            best = Some(i);
        } else {
            break;
        }
    }
    best
}

/// Return the first layer whose bottom is at or above `z`.
fn layer_above(model: &SlicedModel, z: f64) -> Option<usize> {
    for (i, l) in model.layers.iter().enumerate() {
        if l.z_bottom >= z - 1e-6 {
            return Some(i);
        }
    }
    model.layers.len().checked_sub(1)
}

fn spans_at(layer: &Layer, y: f64) -> Vec<(f64, f64)> {
    let polys: Vec<Vec<Vec2>> = layer.contours.iter().map(|c| c.points.clone()).collect();
    poly::region_spans(y, &polys)
}

/// Mark overhang facets that span between two supported sides.
pub fn classify_bridges(
    facets: &mut [OverhangFacet],
    model: &SlicedModel,
    max_span: f64,
    min_span: f64,
) {
    for f in facets.iter_mut() {
        if f.lowest_z <= 1e-6 {
            continue;
        }
        let Some(li) = layer_below(model, f.lowest_z + 1e-6) else {
            continue;
        };
        let layer = &model.layers[li];
        let (lo, hi) = poly::bounds_2d(&f.projected);
        let cx = (lo.x + hi.x) * 0.5;
        let cy = (lo.y + hi.y) * 0.5;
        let width = hi.x - lo.x;
        let height = hi.y - lo.y;
        if width > max_span && height > max_span {
            continue;
        }
        let hspans = spans_at(layer, cy);
        let vspans = vertical_spans_at(layer, cx);
        let h_bridge = span_has_gap(&hspans, lo.x, hi.x, min_span, max_span)
            && width <= max_span;
        let v_bridge = span_has_gap(&vspans, lo.y, hi.y, min_span, max_span)
            && height <= max_span;
        f.bridge = h_bridge || v_bridge;
    }
}

/// True if two supported intervals inside `[lo, hi]` enclose a gap that is
/// short enough to bridge.
fn span_has_gap(
    spans: &[(f64, f64)],
    lo: f64,
    hi: f64,
    min_span: f64,
    max_span: f64,
) -> bool {
    if spans.len() < 2 {
        return false;
    }
    let mut filtered: Vec<(f64, f64)> = spans
        .iter()
        .copied()
        .filter(|&(a, b)| b >= lo - 1e-6 && a <= hi + 1e-6 && b > a)
        .collect();
    filtered.sort_by(|a, b| a.0.total_cmp(&b.0));
    for w in filtered.windows(2) {
        let gap = w[1].0 - w[0].1;
        if gap >= min_span && gap <= max_span {
            return true;
        }
    }
    false
}

/// Vertical intervals of the part at a given x. Uses the vertex heights as
/// scanline boundaries and a point-in-region test at each interval midpoint.
fn vertical_spans_at(layer: &Layer, x: f64) -> Vec<(f64, f64)> {
    let polys: Vec<Vec<Vec2>> = layer.contours.iter().map(|c| c.points.clone()).collect();
    let mut ys: Vec<f64> = Vec::new();
    for c in &layer.contours {
        for &p in &c.points {
            ys.push(p.y);
        }
    }
    ys.sort_by(|a, b| a.total_cmp(b));
    ys.dedup_by(|a, b| (*a - *b).abs() <= 1e-9);
    let mut out: Vec<(f64, f64)> = Vec::new();
    for w in ys.windows(2) {
        let ym = 0.5 * (w[0] + w[1]);
        if poly::point_in_region(Vec2::new(x, ym), &polys) {
            match out.last_mut() {
                Some(last) if (last.1 - w[0]).abs() <= 1e-9 => last.1 = w[1],
                _ => out.push((w[0], w[1])),
            }
        }
    }
    out
}

/// Generate supports and bridge paths for a sliced model.
pub fn generate_supports(
    mesh: &Mesh,
    model: &SlicedModel,
    params: SupportParams,
) -> SupportPlan {
    let mut plan = SupportPlan::default();
    if !params.enabled || model.layers.is_empty() {
        return plan;
    }
    let mut facets = detect_overhangs(mesh, params.overhang);
    classify_bridges(
        &mut facets,
        model,
        params.max_bridge_span,
        params.min_bridge_span,
    );
    plan.facets = facets.clone();
    if plan.facets.is_empty() {
        return plan;
    }
    let opts = OffsetOptions::default();
    // Facets grouped by the last support layer under them. Each group is
    // unioned once and reused for every layer below.
    let mut groups: HashMap<usize, Vec<Vec<Vec2>>> = HashMap::new();
    let mut bridge_layers: HashMap<usize, Vec<OverhangFacet>> = HashMap::new();
    for f in &plan.facets {
        if f.bridge {
            if let Some(li) = layer_above(model, f.lowest_z - 1e-6) {
                bridge_layers.entry(li).or_default().push(f.clone());
            }
            continue;
        }
        let start = layer_below(model, f.lowest_z - params.z_clearance);
        let Some(start) = start else {
            continue;
        };
        let mut tri = f.projected;
        // Overhang projections are unioned under positive winding; make each
        // triangle counter-clockwise so that rule is well-defined.
        if poly::signed_area(&tri) < 0.0 {
            tri.swap(1, 2);
        }
        groups.entry(start).or_default().push(tri.to_vec());
    }
    let mut group_list: Vec<(usize, Vec<Contour>)> = Vec::new();
    for (start, paths) in groups {
        let mut region = resolve_region(&paths, &opts);
        if params.margin > 1e-9 && !region.contours.is_empty() {
            region = offset_contours(&region.contours, params.margin, &opts);
        }
        if region.truncated {
            plan.warnings
                .push(format!("support footprint at layer {start} was truncated"));
        }
        if !region.contours.is_empty() {
            group_list.push((start, region.contours));
        }
    }
    group_list.sort_by_key(|(s, _)| *s);
    if group_list.is_empty() && bridge_layers.is_empty() {
        return plan;
    }

    let spacing = (params.line_width / params.density.clamp(0.02, 1.0)).max(0.2);
    for (li, layer) in model.layers.iter().enumerate() {
        let mut paths: Vec<Vec<Vec2>> = Vec::new();
        let mut seen: HashMap<(i64, i64, i64, i64), ()> = HashMap::new();
        for (start, contours) in &group_list {
            if *start < li {
                continue;
            }
            // Support lives below its overhang only.
            if contours.is_empty() {
                continue;
            }
            let (lo, hi) = infill_bounds(contours);
            let mut y = lo.y + spacing * 0.5;
            while y < hi.y {
                let support_spans = poly::region_spans(
                    y,
                    &contours.iter().map(|c| c.points.clone()).collect::<Vec<_>>(),
                );
                if !support_spans.is_empty() {
                    let part_spans = spans_at(layer, y);
                    for (x0, x1) in subtract_intervals(&support_spans, &part_spans, params.x_clearance)
                    {
                        if x1 - x0 < 0.1 {
                            continue;
                        }
                        let a = Vec2::new(x0, y);
                        let b = Vec2::new(x1, y);
                        let key = (
                            (a.x * 1e5).round() as i64,
                            (a.y * 1e5).round() as i64,
                            (b.x * 1e5).round() as i64,
                            (b.y * 1e5).round() as i64,
                        );
                        if seen.insert(key, ()).is_none() {
                            paths.push(vec![a, b]);
                        }
                        if paths.len() >= params.max_paths_per_layer {
                            plan.warnings
                                .push(format!("support path limit hit on layer {li}"));
                            break;
                        }
                    }
                }
                y += spacing;
                if paths.len() >= params.max_paths_per_layer {
                    break;
                }
            }
            if paths.len() >= params.max_paths_per_layer {
                break;
            }
        }
        paths.sort_by(|a, b| {
            a[0].y
                .total_cmp(&b[0].y)
                .then(a[0].x.total_cmp(&b[0].x))
                .then(a[1].x.total_cmp(&b[1].x))
        });
        let length: f64 = paths
            .iter()
            .map(|p| p[0].distance(p[1]))
            .sum::<f64>();
        plan.layers.push(SupportLayer {
            layer_index: li,
            paths,
            length,
        });
    }
    // Bridge paths: gaps between part spans on the layer below the bridge.
    let mut bridge_layer_ids: Vec<usize> = bridge_layers.keys().copied().collect();
    bridge_layer_ids.sort_unstable();
    for li in bridge_layer_ids {
        let Some(facets) = bridge_layers.get(&li) else {
            continue;
        };
        if li == 0 {
            continue;
        }
        let below = &model.layers[li - 1];
        let mut bbox: Option<(Vec2, Vec2)> = None;
        for f in facets {
            let (a, b) = poly::bounds_2d(&f.projected);
            bbox = Some(match bbox {
                None => (a, b),
                Some((lo, hi)) => (lo.min(a), hi.max(b)),
            });
        }
        let Some((lo, hi)) = bbox else { continue };
        let mut y = lo.y + params.line_width * 0.5;
        let mut count = 0usize;
        while y < hi.y && count < params.max_paths_per_layer {
            let spans = spans_at(below, y);
            for w in spans.windows(2) {
                let (_, end) = w[0];
                let (start, _) = w[1];
                let gap = start - end;
                if gap >= params.min_bridge_span
                    && gap <= params.max_bridge_span
                    && end <= hi.x
                    && start >= lo.x
                {
                    plan.bridges.push(BridgePath {
                        layer_index: li,
                        points: vec![Vec2::new(end, y), Vec2::new(start, y)],
                        left_anchor: Vec2::new(end, y),
                        right_anchor: Vec2::new(start, y),
                    });
                    count += 1;
                }
            }
            y += params.line_width;
        }
    }
    plan.support_length = plan.layers.iter().map(|l| l.length).sum();
    let avg_height = model
        .layers
        .first()
        .map(|l| l.z_top - l.z_bottom)
        .unwrap_or(0.2);
    plan.support_volume = plan.support_length * params.line_width * avg_height;
    plan
}

fn infill_bounds(contours: &[Contour]) -> (Vec2, Vec2) {
    let mut lo = Vec2::new(f64::INFINITY, f64::INFINITY);
    let mut hi = Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY);
    for c in contours {
        lo = lo.min(c.bounds.0);
        hi = hi.max(c.bounds.1);
    }
    if !lo.is_finite() {
        (Vec2::ZERO, Vec2::ZERO)
    } else {
        (lo, hi)
    }
}

/// Subtract blocked x intervals (expanded by `clearance`) from source spans.
pub fn subtract_intervals(
    source: &[(f64, f64)],
    blocked: &[(f64, f64)],
    clearance: f64,
) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    for &(a, b) in source {
        let mut pieces = vec![(a, b)];
        for &(c, d) in blocked {
            let c = c - clearance;
            let d = d + clearance;
            let mut next = Vec::new();
            for (x0, x1) in pieces {
                if d <= x0 || c >= x1 {
                    next.push((x0, x1));
                } else {
                    if c > x0 {
                        next.push((x0, c.min(x1)));
                    }
                    if d < x1 {
                        next.push((d.max(x0), x1));
                    }
                }
            }
            pieces = next;
            if pieces.is_empty() {
                break;
            }
        }
        out.extend(pieces);
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use layer_slice::slice_uniform;

    fn slab_on_stilts() -> Mesh {
        // Two towers and a bridge slab between them.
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

    fn overhang_shelf() -> Mesh {
        // A shelf cantilevered out over empty space above a small base.
        let mut mesh = Mesh::default();
        let parts = [
            Mesh::box_mesh(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 8.0)),
            Mesh::box_mesh(Vec3::new(0.0, 0.0, 8.0), Vec3::new(20.0, 10.0, 11.0)),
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
    fn detects_downward_faces_only() {
        let m = overhang_shelf();
        let facets = detect_overhangs(&m, OverhangParams::default());
        assert!(!facets.is_empty());
        for f in &facets {
            assert!(f.normal.z < -0.7);
            assert!(f.lowest_z > 0.0);
        }
        let cube = Mesh::cube(10.0);
        let facets = detect_overhangs(&cube, OverhangParams::default());
        assert!(facets.is_empty(), "bed faces should not need support");
    }

    #[test]
    fn angle_threshold_is_respected() {
        // A sloped roof mesh with 30 degree faces.
        let mut m = Mesh::cylinder(10.0, 10.0, 32);
        m.translate(Vec3::new(0.0, 0.0, 0.0));
        let facets = detect_overhangs(
            &m,
            OverhangParams {
                max_angle_deg: 30.0,
                ..Default::default()
            },
        );
        // The vertical walls have n.z = 0, so they are not overhangs.
        assert!(facets.iter().all(|f| f.normal.z < -0.8));
    }

    #[test]
    fn supports_are_under_overhangs_and_clipped() {
        let m = overhang_shelf();
        let model = slice_uniform(&m, 1.0).unwrap();
        let plan = generate_supports(&m, &model, SupportParams::default());
        assert!(!plan.facets.is_empty());
        assert!(!plan.layers.is_empty());
        let total: usize = plan.layers.iter().map(|l| l.paths.len()).sum();
        assert!(total > 0, "no support generated");
        for l in &plan.layers {
            let layer = &model.layers[l.layer_index];
            for p in &l.paths {
                for q in p {
                    assert!(
                        q.x >= -1.0 && q.x <= 21.0 && q.y >= -1.0 && q.y <= 11.0,
                        "support outside model: {q:?}"
                    );
                }
                let mid = p[0].lerp(p[1], 0.5);
                assert!(
                    !layer.contains_point(mid),
                    "support inside part on layer {}: {mid:?}",
                    l.layer_index
                );
            }
        }
    }

    #[test]
    fn bridge_is_detected_and_spans_gap() {
        let m = slab_on_stilts();
        let model = slice_uniform(&m, 1.0).unwrap();
        let mut params = SupportParams::default();
        params.overhang.max_angle_deg = 60.0;
        let plan = generate_supports(&m, &model, params);
        let bridges = plan.facets.iter().filter(|f| f.bridge).count();
        assert!(bridges > 0, "no bridge facets: {:?}", plan.facets.len());
        assert!(!plan.bridges.is_empty(), "no bridge paths");
        for b in &plan.bridges {
            let len = b.points[0].distance(b.points[1]);
            assert!(len >= params.min_bridge_span);
            assert!(len <= params.max_bridge_span);
            assert!(b.left_anchor.x < b.right_anchor.x);
        }
    }

    #[test]
    fn no_supports_when_disabled() {
        let m = overhang_shelf();
        let model = slice_uniform(&m, 1.0).unwrap();
        let plan = generate_supports(
            &m,
            &model,
            SupportParams {
                enabled: false,
                ..Default::default()
            },
        );
        assert!(plan.layers.is_empty());
        assert!(plan.bridges.is_empty());
    }

    #[test]
    fn support_is_deterministic() {
        let m = overhang_shelf();
        let model = slice_uniform(&m, 1.0).unwrap();
        let a = generate_supports(&m, &model, SupportParams::default());
        let b = generate_supports(&m, &model, SupportParams::default());
        assert_eq!(a, b);
    }

    #[test]
    fn subtract_intervals_basics() {
        assert_eq!(
            subtract_intervals(&[(0.0, 10.0)], &[(3.0, 5.0)], 0.0),
            vec![(0.0, 3.0), (5.0, 10.0)]
        );
        assert_eq!(
            subtract_intervals(&[(0.0, 10.0)], &[(-1.0, 11.0)], 0.0),
            Vec::<(f64, f64)>::new()
        );
        assert_eq!(
            subtract_intervals(&[(0.0, 4.0), (6.0, 10.0)], &[(3.0, 7.0)], 0.0),
            vec![(0.0, 3.0), (7.0, 10.0)]
        );
        assert_eq!(
            subtract_intervals(&[(0.0, 10.0)], &[(3.0, 5.0)], 0.5),
            vec![(0.0, 2.5), (5.5, 10.0)]
        );
    }

    #[test]
    fn layer_helpers() {
        let m = Mesh::cube(10.0);
        let model = slice_uniform(&m, 1.0).unwrap();
        assert_eq!(layer_below(&model, 0.5), None);
        assert_eq!(layer_below(&model, 2.5), Some(1));
        assert_eq!(layer_above(&model, 0.0), Some(0));
        assert_eq!(layer_above(&model, 99.0), Some(model.layers.len() - 1));
    }
}
