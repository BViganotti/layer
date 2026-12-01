//! Property-style checks for winding offsets on generated star polygons.
//! These are internal invariants: area monotonicity, orientation, closure,
//! determinism and behaviour at extreme offsets.

use layer::geom::poly;
use layer::geom::vec::Vec2;
use layer::geom::Rng;
use layer::slice::contour::make_contours;
use layer::slice::offset::{offset_contours, OffsetOptions};

fn star(rng: &mut Rng, points: usize, base: f64, wobble: f64) -> Vec<Vec2> {
    let mut v = Vec::with_capacity(points);
    for i in 0..points {
        let a = i as f64 / points as f64 * std::f64::consts::TAU;
        let r = base * (1.0 + rng.range(-wobble, wobble));
        v.push(Vec2::new(a.cos() * r, a.sin() * r));
    }
    v
}

fn signed_area(contours: &[layer::slice::Contour]) -> f64 {
    contours.iter().map(|c| c.signed_area()).sum()
}

fn assert_clean(contours: &[layer::slice::Contour], label: &str) {
    for c in contours {
        assert!(c.points.len() >= 3, "{label}: short contour");
        assert_eq!(
            poly::count_self_intersections(&c.points, 1),
            0,
            "{label}: self-intersection"
        );
        assert!(c.area > 0.0, "{label}: non-positive area");
        assert_eq!(
            c.is_hole(),
            !c.is_ccw(),
            "{label}: orientation does not match nesting depth"
        );
        for p in &c.points {
            assert!(p.is_finite(), "{label}: non-finite point");
        }
    }
    assert!(
        contours.iter().any(|c| !c.is_hole()),
        "{label}: no exterior"
    );
}

#[test]
fn grow_and_shrink_are_monotonic_and_clean() {
    let mut rng = Rng::new(0x0ff5_0001);
    let opts = OffsetOptions::default();
    for case in 0..16 {
        let n = 12 + (case % 7) * 4;
        let poly0 = make_contours(&[star(&mut rng, n, 10.0, 0.35)], 1e-9);
        assert_eq!(poly0.len(), 1);
        let base = signed_area(&poly0);
        let mut prev = base;
        for d in [0.25, 0.5, 1.0, 2.0] {
            let grown = offset_contours(&poly0, d, &opts);
            assert_clean(&grown.contours, &format!("case {case} grow {d}"));
            let area = signed_area(&grown.contours);
            assert!(
                area > prev - 1e-6,
                "case {case}: grow {d} shrank ({prev} -> {area})"
            );
            assert!(area.is_finite());
            prev = area;
        }
        prev = base;
        for d in [0.25, 0.5, 1.0, 2.0] {
            let shrunk = offset_contours(&poly0, -d, &opts);
            let area = signed_area(&shrunk.contours);
            if !shrunk.contours.is_empty() {
                assert_clean(&shrunk.contours, &format!("case {case} shrink {d}"));
                assert!(
                    area < prev + 1e-6,
                    "case {case}: shrink {d} grew ({prev} -> {area})"
                );
                assert!(area <= base + 1e-6);
            }
            prev = area.max(0.0);
        }
    }
}

#[test]
fn zero_offset_preserves_area_and_is_idempotent() {
    let mut rng = Rng::new(0x0ff5_0002);
    let opts = OffsetOptions::default();
    for _ in 0..10 {
        let contour = make_contours(&[star(&mut rng, 24, 12.0, 0.3)], 1e-9);
        let a = signed_area(&contour);
        let cleaned = offset_contours(&contour, 0.0, &opts);
        assert!((signed_area(&cleaned.contours) - a).abs() < 1e-5);
        let again = offset_contours(&cleaned.contours, 0.0, &opts);
        assert!((signed_area(&again.contours) - a).abs() < 1e-5);
        assert_eq!(cleaned.contours, again.contours);
    }
}

#[test]
fn holes_are_preserved_and_nested() {
    let mut rng = Rng::new(0x0ff5_0003);
    let opts = OffsetOptions::default();
    let outer = star(&mut rng, 24, 18.0, 0.15);
    let mut inner = star(&mut rng, 24, 6.0, 0.15);
    inner.reverse();
    let region = make_contours(&[outer, inner], 1e-9);
    assert_eq!(region.len(), 2);
    assert_eq!(region.iter().filter(|c| c.is_hole()).count(), 1);
    let grown = offset_contours(&region, 0.5, &opts);
    assert_clean(&grown.contours, "hole grow");
    assert_eq!(grown.contours.iter().filter(|c| c.is_hole()).count(), 1);
    let net = signed_area(&grown.contours);
    assert!(net > signed_area(&region) - 1e-6);
    let shrunk = offset_contours(&region, -0.5, &opts);
    assert_clean(&shrunk.contours, "hole shrink");
    assert_eq!(shrunk.contours.iter().filter(|c| c.is_hole()).count(), 1);
    let net2 = signed_area(&shrunk.contours);
    assert!(net2 < signed_area(&region) + 1e-6);
}

#[test]
fn extremes_do_not_panic_or_overflow() {
    let region = make_contours(
        &[vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(10.0, 0.0),
            Vec2::new(10.0, 10.0),
            Vec2::new(0.0, 10.0),
        ]],
        1e-9,
    );
    let opts = OffsetOptions::default();
    let huge = offset_contours(&region, 1000.0, &opts);
    assert_clean(&huge.contours, "huge grow");
    assert!(signed_area(&huge.contours).is_finite());
    let gone = offset_contours(&region, -1000.0, &opts);
    assert!(gone.contours.is_empty());
    let nan = offset_contours(&region, f64::NAN, &opts);
    assert!(nan.contours.is_empty());
    let inf = offset_contours(&region, f64::INFINITY, &opts);
    assert!(inf.contours.is_empty());
}

#[test]
fn offsets_are_deterministic() {
    let mut rng = Rng::new(0x0ff5_0004);
    let region = make_contours(&[star(&mut rng, 30, 10.0, 0.4)], 1e-9);
    let opts = OffsetOptions::default();
    for d in [-1.0, -0.4, 0.0, 0.4, 1.0, 3.0] {
        let a = offset_contours(&region, d, &opts);
        let b = offset_contours(&region, d, &opts);
        assert_eq!(a, b, "delta {d}");
    }
}

#[test]
fn limits_mark_truncation() {
    let mut rng = Rng::new(0x0ff5_0005);
    let region = make_contours(&[star(&mut rng, 64, 20.0, 0.2)], 1e-9);
    let opts = OffsetOptions {
        max_edges: 10,
        ..Default::default()
    };
    let out = offset_contours(&region, 0.3, &opts);
    assert!(out.truncated, "{out:?}");
}
