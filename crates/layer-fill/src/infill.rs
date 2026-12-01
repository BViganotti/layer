//! Infill patterns clipped to a layer region.
//!
//! Lines and grids are clipped exactly by horizontal scanlines in a rotated
//! frame. The gyroid pattern is a real 2D slice of the gyroid implicit surface,
//! extracted with marching squares and clipped to the region. All generators
//! are deterministic and bounded.

use layer_geom::poly;
use layer_geom::vec::Vec2;
use layer_slice::Contour;

/// Supported infill patterns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InfillPattern {
    Lines,
    Grid,
    Gyroid,
}

impl InfillPattern {
    pub fn as_str(self) -> &'static str {
        match self {
            InfillPattern::Lines => "lines",
            InfillPattern::Grid => "grid",
            InfillPattern::Gyroid => "gyroid",
        }
    }

    pub fn parse(s: &str) -> Option<InfillPattern> {
        match s.to_ascii_lowercase().as_str() {
            "lines" | "line" => Some(InfillPattern::Lines),
            "grid" => Some(InfillPattern::Grid),
            "gyroid" => Some(InfillPattern::Gyroid),
            _ => None,
        }
    }
}

/// Infill parameters.
#[derive(Debug, Clone, Copy)]
pub struct InfillParams {
    pub pattern: InfillPattern,
    /// 0.0 to 1.0. At or above 1.0 the fill is solid.
    pub density: f64,
    /// Extrusion width in mm. Spacing is `width / density`.
    pub line_width: f64,
    /// Base angle in degrees.
    pub angle_deg: f64,
    /// Layer number, used for alternating lines and the gyroid phase.
    pub layer_index: usize,
    /// Rotate lines/grid by 90 degrees on alternating layers.
    pub alternate: bool,
    /// Layer height, used for the gyroid phase.
    pub layer_height: f64,
    /// Sample height of the layer (gyroid phase along Z).
    pub z: f64,
    /// Maximum number of output paths per layer.
    pub max_paths: usize,
    /// Segments shorter than this are dropped.
    pub min_segment: f64,
}

impl Default for InfillParams {
    fn default() -> Self {
        InfillParams {
            pattern: InfillPattern::Lines,
            density: 0.2,
            line_width: 0.45,
            angle_deg: 45.0,
            layer_index: 0,
            alternate: true,
            layer_height: 0.2,
            z: 0.1,
            max_paths: 200_000,
            min_segment: 0.05,
        }
    }
}

/// One infill polyline. Lines and gyroid pieces are open; concentric paths can
/// be closed.
#[derive(Debug, Clone, PartialEq)]
pub struct InfillPath {
    pub points: Vec<Vec2>,
    pub closed: bool,
}

impl InfillPath {
    pub fn length(&self) -> f64 {
        if self.points.len() < 2 {
            return 0.0;
        }
        let mut l = 0.0;
        for w in self.points.windows(2) {
            l += w[0].distance(w[1]);
        }
        if self.closed {
            l += self.points[self.points.len() - 1].distance(self.points[0]);
        }
        l
    }
}

/// Infill generation result.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct InfillResult {
    pub pattern: Option<InfillPattern>,
    pub paths: Vec<InfillPath>,
    pub total_length: f64,
    pub spacing: f64,
    pub region_area: f64,
    pub truncated: bool,
}

impl InfillResult {
    pub fn path_count(&self) -> usize {
        self.paths.len()
    }

    pub fn is_empty(&self) -> bool {
        self.paths.is_empty()
    }
}

/// Generate infill for a layer's *interior* region (already inset by walls).
pub fn generate_infill(contours: &[Contour], params: InfillParams) -> InfillResult {
    let region_area: f64 = contours.iter().map(|c| c.signed_area()).sum();
    let mut result = InfillResult {
        pattern: Some(params.pattern),
        region_area,
        ..Default::default()
    };
    if contours.is_empty() || region_area <= 1e-9 || params.density <= 1e-6 {
        return result;
    }
    let density = params.density.clamp(1e-3, 1.0);
    let width = params.line_width.max(0.05);
    let mut spacing = width / density;
    if density > 0.995 {
        spacing = width * 0.98;
    }
    let (lo, hi) = region_bounds(contours);
    let span_y = hi.y - lo.y;
    // Bound the number of scanlines by widening the spacing if necessary.
    let estimated = if params.pattern == InfillPattern::Grid {
        2.0 * span_y / spacing
    } else {
        span_y / spacing
    };
    if estimated > params.max_paths as f64 {
        let factor = estimated / params.max_paths as f64;
        spacing *= factor;
        result.truncated = true;
    }
    result.spacing = spacing;
    let base_angle = params.angle_deg
        + if params.alternate && params.layer_index % 2 == 1 {
            90.0
        } else {
            0.0
        };
    let angle = base_angle.to_radians();
    match params.pattern {
        InfillPattern::Lines => {
            let mut paths = Vec::new();
            scanline_paths(
                contours,
                angle,
                spacing,
                params.min_segment,
                params.max_paths,
                &mut paths,
                &mut result.truncated,
            );
            result.paths = paths;
        }
        InfillPattern::Grid => {
            let mut paths = Vec::new();
            scanline_paths(
                contours,
                angle,
                spacing,
                params.min_segment,
                params.max_paths / 2,
                &mut paths,
                &mut result.truncated,
            );
            scanline_paths(
                contours,
                angle + std::f64::consts::FRAC_PI_2,
                spacing,
                params.min_segment,
                params.max_paths / 2,
                &mut paths,
                &mut result.truncated,
            );
            result.paths = paths;
        }
        InfillPattern::Gyroid => {
            gyroid_paths(contours, &params, spacing, &mut result);
        }
    }
    result.total_length = result.paths.iter().map(|p| p.length()).sum();
    result
}

/// Bounds of a contour set.
pub fn region_bounds(contours: &[Contour]) -> (Vec2, Vec2) {
    let mut lo = Vec2::new(f64::INFINITY, f64::INFINITY);
    let mut hi = Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY);
    for c in contours {
        lo = lo.min(c.bounds.0);
        hi = hi.max(c.bounds.1);
    }
    if !lo.is_finite() || !hi.is_finite() {
        (Vec2::ZERO, Vec2::ZERO)
    } else {
        (lo, hi)
    }
}

fn rotate(p: Vec2, angle: f64) -> Vec2 {
    let (s, c) = angle.sin_cos();
    Vec2::new(p.x * c - p.y * s, p.x * s + p.y * c)
}

fn scanline_paths(
    contours: &[Contour],
    angle: f64,
    spacing: f64,
    min_segment: f64,
    max_paths: usize,
    out: &mut Vec<InfillPath>,
    truncated: &mut bool,
) {
    if spacing <= 1e-9 || max_paths == 0 {
        return;
    }
    // Rotate the contours so the scanlines are horizontal.
    let rotated: Vec<Vec<Vec2>> = contours
        .iter()
        .map(|c| c.points.iter().map(|&p| rotate(p, -angle)).collect())
        .collect();
    let (lo, hi) = {
        let mut lo = Vec2::new(f64::INFINITY, f64::INFINITY);
        let mut hi = Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY);
        for c in &rotated {
            for &p in c {
                lo = lo.min(p);
                hi = hi.max(p);
            }
        }
        (lo, hi)
    };
    if !lo.is_finite() || !hi.is_finite() || hi.y <= lo.y {
        return;
    }
    let margin = spacing * 0.5;
    let mut y = lo.y + margin;
    let mut line = 0usize;
    while y < hi.y {
        if out.len() >= max_paths {
            *truncated = true;
            break;
        }
        let mut spans = poly::region_spans(y, &rotated);
        if line % 2 == 1 {
            spans.reverse();
        }
        for (x0, x1) in spans {
            if x1 - x0 < min_segment {
                continue;
            }
            let a = rotate(Vec2::new(x0, y), angle);
            let b = rotate(Vec2::new(x1, y), angle);
            out.push(InfillPath {
                points: if line % 2 == 1 {
                    vec![b, a]
                } else {
                    vec![a, b]
                },
                closed: false,
            });
            if out.len() >= max_paths {
                *truncated = true;
                break;
            }
        }
        y += spacing;
        line += 1;
    }
}

fn gyroid_field(p: Vec2, k: f64, z: f64, angle: f64) -> f64 {
    let q = rotate(p, -angle);
    let kz = k * z;
    let sx = (k * q.x).sin();
    let cx = (k * q.x).cos();
    let sy = (k * q.y).sin();
    let cy = (k * q.y).cos();
    // The standard gyroid implicit function, with the Z term fixed by the
    // layer height: sin x cos y + sin y cos z + sin z cos x.
    sx * cy + sy * kz.cos() + kz.sin() * cx
}

fn gyroid_paths(
    contours: &[Contour],
    params: &InfillParams,
    spacing: f64,
    result: &mut InfillResult,
) {
    let (lo, hi) = region_bounds(contours);
    let width = hi.x - lo.x;
    let height = hi.y - lo.y;
    if width <= 1e-9 || height <= 1e-9 {
        return;
    }
    let mut cell = (spacing / 3.0).clamp(0.15, 2.0);
    // Keep the marching-squares grid bounded in memory and time.
    let max_cells = 90_000.0;
    let cells = (width / cell + 1.0) * (height / cell + 1.0);
    if cells > max_cells {
        cell = ((width * height) / max_cells).sqrt();
        result.truncated = true;
    }
    if !cell.is_finite() || cell <= 0.0 {
        return;
    }
    let k = std::f64::consts::PI / spacing.max(0.1);
    let angle = (params.angle_deg
        + if params.alternate && params.layer_index % 2 == 1 {
            90.0
        } else {
            0.0
        })
    .to_radians();
    let nx = ((width / cell).ceil() as usize).min(2000);
    let ny = ((height / cell).ceil() as usize).min(2000);
    let mut field = vec![0.0f64; (nx + 1) * (ny + 1)];
    for iy in 0..=ny {
        for ix in 0..=nx {
            let p = Vec2::new(lo.x + ix as f64 * cell, lo.y + iy as f64 * cell);
            field[iy * (nx + 1) + ix] = gyroid_field(p, k, params.z, angle);
        }
    }
    let mut segments: Vec<(Vec2, Vec2)> = Vec::new();
    let at = |ix: usize, iy: usize| field[iy * (nx + 1) + ix];
    let point = |ix: usize, iy: usize| Vec2::new(lo.x + ix as f64 * cell, lo.y + iy as f64 * cell);
    let interpolate = |p0: Vec2, f0: f64, p1: Vec2, f1: f64| -> Vec2 {
        let denom = f0 - f1;
        if denom.abs() < 1e-15 {
            p0.lerp(p1, 0.5)
        } else {
            p0.lerp(p1, (f0 / denom).clamp(0.0, 1.0))
        }
    };
    'cells: for iy in 0..ny {
        for ix in 0..nx {
            if segments.len() >= params.max_paths {
                result.truncated = true;
                break 'cells;
            }
            let p00 = point(ix, iy);
            let p10 = point(ix + 1, iy);
            let p11 = point(ix + 1, iy + 1);
            let p01 = point(ix, iy + 1);
            let f00 = at(ix, iy);
            let f10 = at(ix + 1, iy);
            let f11 = at(ix + 1, iy + 1);
            let f01 = at(ix, iy + 1);
            let mut pts: Vec<Vec2> = Vec::with_capacity(4);
            let edges = [
                (p00, f00, p10, f10),
                (p10, f10, p11, f11),
                (p11, f11, p01, f01),
                (p01, f01, p00, f00),
            ];
            for (a, fa, b, fb) in edges {
                if (fa < 0.0) != (fb < 0.0) {
                    pts.push(interpolate(a, fa, b, fb));
                }
            }
            match pts.len() {
                2 => segments.push((pts[0], pts[1])),
                4 => {
                    // Ambiguous saddle: use the centre value to choose the
                    // pairing, which gives consistent topology.
                    let centre = 0.25 * (f00 + f10 + f11 + f01);
                    if centre < 0.0 {
                        segments.push((pts[0], pts[1]));
                        segments.push((pts[2], pts[3]));
                    } else {
                        segments.push((pts[1], pts[2]));
                        segments.push((pts[3], pts[0]));
                    }
                }
                _ => {}
            }
        }
    }
    let max = params.max_paths;
    for (a, b) in segments {
        if result.paths.len() >= max {
            result.truncated = true;
            break;
        }
        for (a, b) in clip_segment_to_region(a, b, contours, params.min_segment) {
            result.paths.push(InfillPath {
                points: vec![a, b],
                closed: false,
            });
            if result.paths.len() >= max {
                result.truncated = true;
                break;
            }
        }
    }
}

/// Clip an open segment to a region by sampling, returning inside pieces.
pub fn clip_segment_to_region(
    a: Vec2,
    b: Vec2,
    contours: &[Contour],
    min_segment: f64,
) -> Vec<(Vec2, Vec2)> {
    let len = a.distance(b);
    if len <= 1e-12 {
        return Vec::new();
    }
    let steps = 24usize;
    let mut out = Vec::new();
    let polys: Vec<Vec<Vec2>> = contours.iter().map(|c| c.points.clone()).collect();
    let inside = |t: f64| {
        let p = a.lerp(b, t);
        poly::point_in_region(p, &polys)
    };
    let mut run_start: Option<f64> = None;
    for i in 0..=steps {
        let t = i as f64 / steps as f64;
        // Nudge interior samples away from exact boundary parameter values.
        let ti = if i == 0 {
            0.0
        } else if i == steps {
            1.0
        } else {
            t
        };
        let ok = inside(ti);
        if ok && run_start.is_none() {
            run_start = Some(ti);
        } else if !ok {
            if let Some(s) = run_start.take() {
                let t0 = s;
                let t1 = (i as f64 - 1.0) / steps as f64;
                if (t1 - t0) * len >= min_segment {
                    out.push((a.lerp(b, t0), a.lerp(b, t1)));
                }
            }
        }
    }
    if let Some(s) = run_start {
        if (1.0 - s) * len >= min_segment {
            out.push((a.lerp(b, s), b));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use layer_slice::contour::make_contours;

    fn square_contours(s: f64) -> Vec<Contour> {
        let pts = vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(s, 0.0),
            Vec2::new(s, s),
            Vec2::new(0.0, s),
        ];
        make_contours(&[pts], 1e-9)
    }

    fn hole_contours() -> Vec<Contour> {
        let outer = vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(20.0, 0.0),
            Vec2::new(20.0, 20.0),
            Vec2::new(0.0, 20.0),
        ];
        let mut hole = vec![
            Vec2::new(8.0, 8.0),
            Vec2::new(12.0, 8.0),
            Vec2::new(12.0, 12.0),
            Vec2::new(8.0, 12.0),
        ];
        hole.reverse();
        make_contours(&[outer, hole], 1e-9)
    }

    #[test]
    fn lines_are_inside_and_spaced() {
        let cs = square_contours(20.0);
        let r = generate_infill(
            &cs,
            InfillParams {
                density: 0.2,
                line_width: 0.4,
                angle_deg: 0.0,
                alternate: false,
                ..Default::default()
            },
        );
        assert!(r.path_count() > 8, "{}", r.path_count());
        assert!((r.spacing - 2.0).abs() < 1e-9);
        for p in &r.paths {
            for q in &p.points {
                assert!(q.x >= -1e-9 && q.x <= 20.0 + 1e-9);
                assert!(q.y >= -1e-9 && q.y <= 20.0 + 1e-9);
            }
        }
        // Approximate coverage: total length * spacing should be near area.
        let coverage = r.total_length * r.spacing;
        assert!(
            (coverage - 400.0).abs() / 400.0 < 0.05,
            "coverage {coverage}"
        );
    }

    #[test]
    fn diagonal_lines_stay_inside() {
        let cs = square_contours(10.0);
        let r = generate_infill(
            &cs,
            InfillParams {
                density: 0.3,
                angle_deg: 45.0,
                alternate: false,
                ..Default::default()
            },
        );
        assert!(r.path_count() > 2);
        for p in &r.paths {
            for q in &p.points {
                assert!(
                    q.x >= -1e-9 && q.x <= 10.0 + 1e-9 && q.y >= -1e-9 && q.y <= 10.0 + 1e-9,
                    "{q:?}"
                );
            }
        }
    }

    #[test]
    fn hole_is_respected() {
        let cs = hole_contours();
        let r = generate_infill(
            &cs,
            InfillParams {
                density: 0.2,
                line_width: 0.4,
                angle_deg: 0.0,
                alternate: false,
                ..Default::default()
            },
        );
        assert!(!r.is_empty());
        for p in &r.paths {
            let (a, b) = (p.points[0], p.points[1]);
            // Horizontal lines crossing the hole must be split into two spans.
            if a.y > 8.0 && a.y < 12.0 && a.x < 8.0 && b.x > 12.0 {
                panic!("line crosses hole: {a:?} {b:?}");
            }
        }
        // A horizontal line at y=10 must produce two segments (left and right).
        let at_mid: Vec<_> = r
            .paths
            .iter()
            .filter(|p| (p.points[0].y - 10.0).abs() < 1.01)
            .collect();
        assert!(at_mid.len() >= 2, "{at_mid:?}");
    }

    #[test]
    fn grid_has_two_directions() {
        let cs = square_contours(10.0);
        let r = generate_infill(
            &cs,
            InfillParams {
                pattern: InfillPattern::Grid,
                density: 0.2,
                angle_deg: 0.0,
                alternate: false,
                ..Default::default()
            },
        );
        let horizontal = r
            .paths
            .iter()
            .filter(|p| (p.points[0].y - p.points[1].y).abs() < 1e-9)
            .count();
        let vertical = r
            .paths
            .iter()
            .filter(|p| (p.points[0].x - p.points[1].x).abs() < 1e-9)
            .count();
        assert!(
            horizontal > 0 && vertical > 0,
            "h {horizontal} v {vertical}"
        );
    }

    #[test]
    fn gyroid_is_bounded_and_deterministic() {
        let cs = square_contours(15.0);
        let params = InfillParams {
            pattern: InfillPattern::Gyroid,
            density: 0.15,
            angle_deg: 10.0,
            alternate: false,
            ..Default::default()
        };
        let a = generate_infill(&cs, params);
        let b = generate_infill(&cs, params);
        assert_eq!(a, b);
        assert!(!a.is_empty());
        for p in &a.paths {
            for q in &p.points {
                assert!(q.x >= -1e-6 && q.x <= 15.0 + 1e-6);
                assert!(q.y >= -1e-6 && q.y <= 15.0 + 1e-6);
            }
            let mid = p.points[0].lerp(p.points[1], 0.5);
            assert!(poly::point_in_region(
                mid,
                &cs.iter().map(|c| c.points.clone()).collect::<Vec<_>>()
            ));
        }
    }

    #[test]
    fn zero_density_and_empty_region() {
        let cs = square_contours(10.0);
        let r = generate_infill(
            &cs,
            InfillParams {
                density: 0.0,
                ..Default::default()
            },
        );
        assert!(r.is_empty());
        let r = generate_infill(&[], InfillParams::default());
        assert!(r.is_empty());
    }

    #[test]
    fn solid_density_is_dense() {
        let cs = square_contours(10.0);
        let r = generate_infill(
            &cs,
            InfillParams {
                density: 1.0,
                line_width: 0.5,
                angle_deg: 0.0,
                alternate: false,
                max_paths: 100_000,
                ..Default::default()
            },
        );
        assert!(r.path_count() > 15);
        assert!(r.total_length * 0.49 > 90.0);
    }

    #[test]
    fn path_cap_is_respected() {
        let cs = square_contours(100.0);
        let r = generate_infill(
            &cs,
            InfillParams {
                density: 0.5,
                max_paths: 5,
                ..Default::default()
            },
        );
        assert!(r.path_count() <= 5);
        assert!(r.truncated);
    }

    #[test]
    fn bounds_helper_handles_empty() {
        assert_eq!(region_bounds(&[]), (Vec2::ZERO, Vec2::ZERO));
        let b = region_bounds(&square_contours(3.0));
        assert!(b.0.x.abs() < 1e-9);
        assert!((b.1.x - 3.0).abs() < 1e-9);
    }

    #[test]
    fn pattern_parse_roundtrip() {
        for p in [
            InfillPattern::Lines,
            InfillPattern::Grid,
            InfillPattern::Gyroid,
        ] {
            assert_eq!(InfillPattern::parse(p.as_str()), Some(p));
        }
        assert_eq!(InfillPattern::parse("nope"), None);
    }
}
