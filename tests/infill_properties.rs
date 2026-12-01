//! Infill invariants: paths stay inside the region (including holes), density
//! changes length in the expected direction, patterns stay deterministic and
//! caps are enforced.

use layer::fill::infill::{generate_infill, InfillParams, InfillPattern};
use layer::geom::poly;
use layer::geom::vec::Vec2;
use layer::slice::contour::make_contours;

fn annulus() -> Vec<layer::slice::Contour> {
    let outer = vec![
        Vec2::new(0.0, 0.0),
        Vec2::new(50.0, 0.0),
        Vec2::new(50.0, 50.0),
        Vec2::new(0.0, 50.0),
    ];
    let mut hole = vec![
        Vec2::new(20.0, 20.0),
        Vec2::new(30.0, 20.0),
        Vec2::new(30.0, 30.0),
        Vec2::new(20.0, 30.0),
    ];
    hole.reverse();
    make_contours(&[outer, hole], 1e-9)
}

fn params(pattern: InfillPattern, density: f64, angle: f64, layer: usize) -> InfillParams {
    InfillParams {
        pattern,
        density,
        line_width: 0.45,
        angle_deg: angle,
        layer_index: layer,
        alternate: true,
        layer_height: 0.2,
        z: 0.1 + layer as f64 * 0.2,
        max_paths: 100_000,
        min_segment: 0.05,
    }
}

#[test]
fn all_patterns_stay_inside_region_and_hole() {
    let region = annulus();
    let polys: Vec<Vec<Vec2>> = region.iter().map(|c| c.points.clone()).collect();
    for pattern in [
        InfillPattern::Lines,
        InfillPattern::Grid,
        InfillPattern::Gyroid,
    ] {
        for angle in [0.0, 17.0, 45.0, 90.0, 133.0] {
            let result = generate_infill(&region, params(pattern, 0.25, angle, 3));
            assert!(
                !result.paths.is_empty(),
                "{pattern:?} angle {angle}: no paths"
            );
            assert!(result.total_length > 0.0);
            assert!(!result.truncated);
            for p in &result.paths {
                assert!(p.points.len() >= 2);
                for w in p.points.windows(2) {
                    let mid = w[0].lerp(w[1], 0.5);
                    assert!(
                        poly::point_in_region(mid, &polys),
                        "{pattern:?} angle {angle}: midpoint {mid:?} outside"
                    );
                    assert!(
                        w[0].x >= -1e-6
                            && w[0].x <= 50.0 + 1e-6
                            && w[0].y >= -1e-6
                            && w[0].y <= 50.0 + 1e-6,
                        "{pattern:?}: endpoint outside bbox {:?}",
                        w[0]
                    );
                }
            }
        }
    }
}

#[test]
fn density_increases_length() {
    let region = annulus();
    for pattern in [
        InfillPattern::Lines,
        InfillPattern::Grid,
        InfillPattern::Gyroid,
    ] {
        let low = generate_infill(&region, params(pattern, 0.1, 0.0, 0));
        let high = generate_infill(&region, params(pattern, 0.3, 0.0, 0));
        assert!(
            high.total_length > low.total_length,
            "{pattern:?}: {} -> {}",
            low.total_length,
            high.total_length
        );
        if pattern == InfillPattern::Lines {
            let ratio = high.total_length / low.total_length.max(1e-9);
            assert!((2.0..4.5).contains(&ratio), "line ratio {ratio}");
        }
    }
}

#[test]
fn spacing_follows_width_and_density() {
    let region = annulus();
    let r = generate_infill(&region, params(InfillPattern::Lines, 0.2, 0.0, 0));
    assert!((r.spacing - 2.25).abs() < 1e-9);
    let solid = generate_infill(&region, params(InfillPattern::Lines, 1.0, 0.0, 0));
    assert!((solid.spacing - 0.45 * 0.98).abs() < 1e-9);
}

#[test]
fn layer_alternation_changes_angle() {
    let region = annulus();
    let even = generate_infill(&region, params(InfillPattern::Lines, 0.2, 0.0, 0));
    let odd = generate_infill(&region, params(InfillPattern::Lines, 0.2, 0.0, 1));
    let even_h = even
        .paths
        .iter()
        .filter(|p| (p.points[0].y - p.points[1].y).abs() < 1e-9)
        .count();
    let odd_v = odd
        .paths
        .iter()
        .filter(|p| (p.points[0].x - p.points[1].x).abs() < 1e-9)
        .count();
    assert!(even_h > 0);
    assert!(odd_v > 0);
    assert!(even
        .paths
        .iter()
        .all(|p| (p.points[0].y - p.points[1].y).abs() < 1e-9));
    assert!(odd
        .paths
        .iter()
        .all(|p| (p.points[0].x - p.points[1].x).abs() < 1e-9));
}

#[test]
fn infill_is_deterministic() {
    let region = annulus();
    for pattern in [
        InfillPattern::Lines,
        InfillPattern::Grid,
        InfillPattern::Gyroid,
    ] {
        let a = generate_infill(&region, params(pattern, 0.2, 33.0, 5));
        let b = generate_infill(&region, params(pattern, 0.2, 33.0, 5));
        assert_eq!(a, b, "{pattern:?}");
    }
}

#[test]
fn path_caps_are_enforced() {
    let region = annulus();
    for pattern in [
        InfillPattern::Lines,
        InfillPattern::Grid,
        InfillPattern::Gyroid,
    ] {
        let mut p = params(pattern, 0.9, 0.0, 0);
        p.max_paths = 7;
        let r = generate_infill(&region, p);
        assert!(r.paths.len() <= 7, "{pattern:?}: {}", r.paths.len());
        assert!(r.truncated, "{pattern:?}");
    }
}

#[test]
fn empty_and_zero_density() {
    let region = annulus();
    let empty = generate_infill(&[], params(InfillPattern::Lines, 0.2, 0.0, 0));
    assert!(empty.is_empty());
    let zero = generate_infill(&region, params(InfillPattern::Gyroid, 0.0, 0.0, 0));
    assert!(zero.is_empty());
}

#[test]
fn large_region_is_bounded() {
    let outer = vec![
        Vec2::new(0.0, 0.0),
        Vec2::new(300.0, 0.0),
        Vec2::new(300.0, 300.0),
        Vec2::new(0.0, 300.0),
    ];
    let region = make_contours(&[outer], 1e-9);
    for pattern in [
        InfillPattern::Lines,
        InfillPattern::Grid,
        InfillPattern::Gyroid,
    ] {
        let mut p = params(pattern, 1.0, 45.0, 0);
        p.max_paths = 2000;
        let r = generate_infill(&region, p);
        assert!(r.paths.len() <= 2000);
        assert!(r.total_length.is_finite());
    }
}
