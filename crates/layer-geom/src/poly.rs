//! Polygon predicates and utilities shared by slicing, offsetting and infill.
//!
//! Conventions used across Layer:
//! - Counter-clockwise (positive signed area) contours bound solid material.
//! - Clockwise (negative signed area) contours are holes.
//! - "Region" means the set of contours evaluated with the non-zero winding
//!   rule, which handles nested islands and holes correctly.

use crate::aabb::Aabb;
use crate::vec::{Vec2, Vec3};

/// Signed area of a closed polygon. Positive means counter-clockwise.
pub fn signed_area(points: &[Vec2]) -> f64 {
    if points.len() < 3 {
        return 0.0;
    }
    let mut s = 0.0;
    let mut prev = points[points.len() - 1];
    for &p in points {
        s += prev.x * p.y - p.x * prev.y;
        prev = p;
    }
    s * 0.5
}

/// Absolute area of a closed polygon.
pub fn polygon_area(points: &[Vec2]) -> f64 {
    signed_area(points).abs()
}

/// Total length of the closed polygon boundary.
pub fn polygon_perimeter(points: &[Vec2]) -> f64 {
    if points.len() < 2 {
        return 0.0;
    }
    let mut total = 0.0;
    let mut prev = points[points.len() - 1];
    for &p in points {
        total += p.distance(prev);
        prev = p;
    }
    total
}

/// Area weighted centroid of a closed polygon.
pub fn polygon_centroid(points: &[Vec2]) -> Vec2 {
    let area = signed_area(points);
    if points.len() < 3 || area.abs() < 1e-12 {
        if points.is_empty() {
            return Vec2::ZERO;
        }
        let mut sum = Vec2::ZERO;
        for &p in points {
            sum += p;
        }
        return sum / points.len() as f64;
    }
    let mut cx = 0.0;
    let mut cy = 0.0;
    let mut prev = points[points.len() - 1];
    for &p in points {
        let cross = prev.x * p.y - p.x * prev.y;
        cx += (prev.x + p.x) * cross;
        cy += (prev.y + p.y) * cross;
        prev = p;
    }
    Vec2::new(cx / (6.0 * area), cy / (6.0 * area))
}

/// XY bounds and z span of a contour at a given layer height.
pub fn contour_bounds(points: &[Vec2], z: f64) -> Aabb {
    let mut b = Aabb::EMPTY;
    for &p in points {
        b.expand(Vec3::new(p.x, p.y, z));
    }
    b
}

/// 2D bounds helper.
pub fn bounds_2d(points: &[Vec2]) -> (Vec2, Vec2) {
    if points.is_empty() {
        return (Vec2::ZERO, Vec2::ZERO);
    }
    let mut min = points[0];
    let mut max = points[0];
    for &p in points {
        min = min.min(p);
        max = max.max(p);
    }
    (min, max)
}

/// Ensure counter-clockwise orientation. Returns true if the polygon was
/// reversed.
pub fn make_ccw(points: &mut Vec<Vec2>) -> bool {
    if signed_area(points) < 0.0 {
        points.reverse();
        true
    } else {
        false
    }
}

/// Ensure clockwise orientation. Returns true if the polygon was reversed.
pub fn make_cw(points: &mut Vec<Vec2>) -> bool {
    if signed_area(points) > 0.0 {
        points.reverse();
        true
    } else {
        false
    }
}

/// Remove consecutive duplicate points (including the wrap-around pair).
pub fn dedup_points(points: &mut Vec<Vec2>, eps: f64) -> usize {
    let before = points.len();
    if points.is_empty() {
        return 0;
    }
    let mut out: Vec<Vec2> = Vec::with_capacity(points.len());
    for &p in points.iter() {
        if out
            .last()
            .map(|&q| !q.approx_eq(p, eps))
            .unwrap_or(true)
        {
            out.push(p);
        }
    }
    while out.len() > 1 {
        let first = out[0];
        let last = out[out.len() - 1];
        if first.approx_eq(last, eps) {
            out.pop();
        } else {
            break;
        }
    }
    *points = out;
    before - points.len()
}

/// Remove points that lie on the segment between their neighbours.
pub fn remove_collinear(points: &mut Vec<Vec2>, eps: f64) -> usize {
    if points.len() < 3 {
        return 0;
    }
    let before = points.len();
    let mut changed = true;
    while changed {
        changed = false;
        let n = points.len();
        if n < 3 {
            break;
        }
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            let prev = points[(i + n - 1) % n];
            let cur = points[i];
            let next = points[(i + 1) % n];
            let a = cur - prev;
            let b = next - cur;
            let a_len = a.length();
            let b_len = b.length();
            if a_len <= eps || b_len <= eps {
                changed = true;
                continue;
            }
            // Distance of cur from the line prev-next, and the turn angle.
            let area = a.cross(b) * 0.5;
            let base = prev.distance(next);
            let height = if base > eps {
                (area * 2.0 / base).abs()
            } else {
                0.0
            };
            let dot = a.dot(b);
            if height <= eps && dot > 0.0 {
                changed = true;
                continue;
            }
            out.push(cur);
        }
        if out.len() == n {
            break;
        }
        points.clear();
        points.extend(out);
    }
    before.saturating_sub(points.len())
}

/// Douglas-Peucker simplification of an open polyline.
pub fn simplify_open(points: &[Vec2], tolerance: f64) -> Vec<Vec2> {
    if points.len() < 3 || tolerance <= 0.0 {
        return points.to_vec();
    }
    let mut keep = vec![false; points.len()];
    keep[0] = true;
    keep[points.len() - 1] = true;
    let mut stack = vec![(0usize, points.len() - 1)];
    while let Some((a, b)) = stack.pop() {
        if b <= a + 1 {
            continue;
        }
        let pa = points[a];
        let pb = points[b];
        let mut best = 0.0;
        let mut best_i = a;
        for i in (a + 1)..b {
            let d = distance_to_segment(points[i], pa, pb);
            if d > best {
                best = d;
                best_i = i;
            }
        }
        if best > tolerance {
            keep[best_i] = true;
            stack.push((a, best_i));
            stack.push((best_i, b));
        }
    }
    points
        .iter()
        .zip(keep.iter())
        .filter_map(|(&p, &k)| if k { Some(p) } else { None })
        .collect()
}

/// Simplify a closed polygon, keeping it closed.
pub fn simplify_closed(points: &[Vec2], tolerance: f64) -> Vec<Vec2> {
    if points.len() < 4 || tolerance <= 0.0 {
        return points.to_vec();
    }
    // Split at the two points farthest apart to avoid an artificial seam.
    let mut far = (0usize, 0usize);
    let mut best = -1.0;
    let step = (points.len() / 8).max(1);
    for i in (0..points.len()).step_by(step) {
        for j in (0..points.len()).step_by(step) {
            let d = points[i].distance(points[j]);
            if d > best {
                best = d;
                far = (i, j);
            }
        }
    }
    let (a, b) = far;
    let n = points.len();
    let mut first = Vec::new();
    let mut i = a;
    loop {
        first.push(points[i]);
        if i == b {
            break;
        }
        i = (i + 1) % n;
    }
    let mut second = Vec::new();
    let mut i = b;
    loop {
        second.push(points[i]);
        if i == a {
            break;
        }
        i = (i + 1) % n;
    }
    let mut out = simplify_open(&first, tolerance);
    let tail = simplify_open(&second, tolerance);
    out.extend(tail.into_iter().skip(1));
    if out.len() > 1 {
        out.pop(); // second ends at first point
    }
    dedup_points(&mut out, tolerance * 1e-6 + 1e-12);
    if out.len() < 3 {
        points.to_vec()
    } else {
        out
    }
}

/// Winding number of `p` with respect to a closed polygon.
pub fn winding_number(p: Vec2, points: &[Vec2]) -> i32 {
    let n = points.len();
    if n < 3 {
        return 0;
    }
    let mut wn = 0;
    let mut a = points[n - 1];
    for &b in points {
        if a.y <= p.y {
            if b.y > p.y && (b - a).cross(p - a) > 0.0 {
                wn += 1;
            }
        } else if b.y <= p.y && (b - a).cross(p - a) < 0.0 {
            wn -= 1;
        }
        a = b;
    }
    wn
}

/// Non-zero winding point-in-polygon test.
pub fn point_in_polygon(p: Vec2, points: &[Vec2]) -> bool {
    winding_number(p, points) != 0
}

/// Non-zero winding test against a multi-contour region.
pub fn point_in_region(p: Vec2, contours: &[Vec<Vec2>]) -> bool {
    let mut total = 0;
    for c in contours {
        total += winding_number(p, c);
    }
    total != 0
}

/// Sum of signed areas of a region. This is the material area under the
/// non-zero winding convention when contours are correctly oriented.
pub fn region_area(contours: &[Vec<Vec2>]) -> f64 {
    contours.iter().map(|c| signed_area(c)).sum()
}

/// True if the polygon is closed under the given tolerance (first == last is
/// not required; polygons are implicitly closed).
pub fn is_closed(points: &[Vec2], eps: f64) -> bool {
    points.len() >= 3
        && points
            .first()
            .zip(points.last())
            .map(|(a, b)| a.approx_eq(*b, eps))
            .unwrap_or(false)
}

/// Closest distance from a point to a segment.
pub fn distance_to_segment(p: Vec2, a: Vec2, b: Vec2) -> f64 {
    let ab = b - a;
    let len_sq = ab.length_sq();
    if len_sq <= 1e-30 {
        return p.distance(a);
    }
    let t = ((p - a).dot(ab) / len_sq).clamp(0.0, 1.0);
    p.distance(a + ab * t)
}

/// Distance from a point to the polygon boundary.
pub fn distance_to_boundary(p: Vec2, points: &[Vec2]) -> f64 {
    if points.len() < 2 {
        return f64::INFINITY;
    }
    let mut best = f64::INFINITY;
    let mut a = points[points.len() - 1];
    for &b in points {
        best = best.min(distance_to_segment(p, a, b));
        a = b;
    }
    best
}

/// Orientation predicate for three points: positive for a left turn.
pub fn orient(a: Vec2, b: Vec2, c: Vec2) -> f64 {
    (b - a).cross(c - a)
}

/// Proper intersection of two segments, excluding mere endpoint touching when
/// the segments are parallel. Returns the intersection point.
pub fn segment_intersection(a: Vec2, b: Vec2, c: Vec2, d: Vec2) -> Option<Vec2> {
    let r = b - a;
    let s = d - c;
    let denom = r.cross(s);
    let qp = c - a;
    if denom.abs() < 1e-14 {
        return None;
    }
    let t = qp.cross(s) / denom;
    let u = qp.cross(r) / denom;
    if (-1e-12..=1.0 + 1e-12).contains(&t) && (-1e-12..=1.0 + 1e-12).contains(&u) {
        Some(a + r * t.clamp(0.0, 1.0))
    } else {
        None
    }
}

/// True if two segments properly cross (not counting touching endpoints).
pub fn segments_cross(a: Vec2, b: Vec2, c: Vec2, d: Vec2) -> bool {
    let o1 = orient(a, b, c);
    let o2 = orient(a, b, d);
    let o3 = orient(c, d, a);
    let o4 = orient(c, d, b);
    if ((o1 > 0.0 && o2 < 0.0) || (o1 < 0.0 && o2 > 0.0))
        && ((o3 > 0.0 && o4 < 0.0) || (o3 < 0.0 && o4 > 0.0))
    {
        return true;
    }
    false
}

/// True if a closed polygon has a self-intersection between non-adjacent
/// edges.
pub fn self_intersects(points: &[Vec2]) -> bool {
    let n = points.len();
    if n < 4 {
        return false;
    }
    for i in 0..n {
        let a = points[i];
        let b = points[(i + 1) % n];
        for j in (i + 2)..n {
            if i == 0 && j == n - 1 {
                continue;
            }
            if j == i + 1 {
                continue;
            }
            let c = points[j];
            let d = points[(j + 1) % n];
            if segments_cross(a, b, c, d) {
                return true;
            }
        }
    }
    false
}

/// Count self-intersections, bounded by `limit`; returns as soon as the limit
/// is exceeded.
pub fn count_self_intersections(points: &[Vec2], limit: usize) -> usize {
    let n = points.len();
    let mut count = 0;
    for i in 0..n {
        let a = points[i];
        let b = points[(i + 1) % n];
        for j in (i + 2)..n {
            if i == 0 && j == n - 1 {
                continue;
            }
            if j == i + 1 {
                continue;
            }
            let c = points[j];
            let d = points[(j + 1) % n];
            if segments_cross(a, b, c, d) {
                count += 1;
                if count >= limit {
                    return count;
                }
            }
        }
    }
    count
}

/// True if all coordinates are finite and the polygon has area.
pub fn is_valid_polygon(points: &[Vec2], eps: f64) -> bool {
    points.len() >= 3
        && points.iter().all(|p| p.is_finite())
        && points
            .iter()
            .zip(points.iter().cycle().skip(1))
            .all(|(a, b)| a.distance(*b) > eps)
        && polygon_area(points) > eps * eps
}

/// Rotate a polygon so the lexicographically smallest point comes first. Makes
/// output deterministic.
pub fn canonicalize(points: &mut [Vec2]) {
    if points.is_empty() {
        return;
    }
    let mut best = 0;
    for i in 1..points.len() {
        let p = points[i];
        let q = points[best];
        if p.x < q.x || (p.x == q.x && p.y < q.y) {
            best = i;
        }
    }
    points.rotate_left(best);
}

/// Ear-clipping triangulation of a simple polygon. Returns triangle indices
/// into the input. Returns an empty vector for invalid input. The polygon is
/// assumed simple; callers must clean first.
pub fn triangulate(points: &[Vec2]) -> Vec<[usize; 3]> {
    let n = points.len();
    if n < 3 {
        return Vec::new();
    }
    let mut idx: Vec<usize> = (0..n).collect();
    if signed_area(points) < 0.0 {
        idx.reverse();
    }
    let mut out = Vec::with_capacity(n.saturating_sub(2));
    let mut guard = 0;
    while idx.len() > 3 && guard < n * n + 64 {
        guard += 1;
        let m = idx.len();
        let mut clipped = false;
        for i in 0..m {
            let ia = idx[(i + m - 1) % m];
            let ib = idx[i];
            let ic = idx[(i + 1) % m];
            let a = points[ia];
            let b = points[ib];
            let c = points[ic];
            if orient(a, b, c) <= 1e-12 {
                continue;
            }
            let mut contains = false;
            for &k in idx.iter() {
                if k == ia || k == ib || k == ic {
                    continue;
                }
                let p = points[k];
                if orient(a, b, p) >= 0.0 && orient(b, c, p) >= 0.0 && orient(c, a, p) >= 0.0
                {
                    contains = true;
                    break;
                }
            }
            if contains {
                continue;
            }
            out.push([ia, ib, ic]);
            idx.remove(i);
            clipped = true;
            break;
        }
        if !clipped {
            break;
        }
    }
    if idx.len() == 3 {
        out.push([idx[0], idx[1], idx[2]]);
    }
    out
}

/// Horizontal intervals of the region at height `y`, using the non-zero
/// winding rule. Endpoints are sorted and paired.
pub fn region_spans(y: f64, contours: &[Vec<Vec2>]) -> Vec<(f64, f64)> {
    let mut crossings: Vec<(f64, i32)> = Vec::new();
    for poly in contours {
        let n = poly.len();
        if n < 3 {
            continue;
        }
        let mut a = poly[n - 1];
        for &b in poly {
            if a.y == b.y {
                a = b;
                continue;
            }
            let (lo, hi, dir) = if a.y < b.y {
                (a, b, 1)
            } else {
                (b, a, -1)
            };
            // Half-open interval avoids double counting shared vertices.
            if y >= lo.y && y < hi.y {
                let t = (y - lo.y) / (hi.y - lo.y);
                crossings.push((lo.x + (hi.x - lo.x) * t, dir));
            }
            a = b;
        }
    }
    crossings.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let mut spans = Vec::new();
    let mut winding = 0;
    let mut start = 0.0;
    for (x, dir) in crossings {
        let was = winding;
        winding += dir;
        if was == 0 && winding != 0 {
            start = x;
        } else if was != 0 && winding == 0 {
            if x > start {
                spans.push((start, x));
            }
        }
    }
    spans
}

/// Clip a closed polygon against a horizontal line at `y`, returning inside
/// intervals.
pub fn clip_line(points: &[Vec2], y: f64) -> Vec<(f64, f64)> {
    region_spans(y, std::slice::from_ref(&points.to_vec()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(s: f64) -> Vec<Vec2> {
        vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(s, 0.0),
            Vec2::new(s, s),
            Vec2::new(0.0, s),
        ]
    }

    #[test]
    fn area_and_orientation() {
        let s = square(10.0);
        assert!((signed_area(&s) - 100.0).abs() < 1e-9);
        let mut r = s.clone();
        r.reverse();
        assert!((signed_area(&r) + 100.0).abs() < 1e-9);
        assert_eq!(polygon_area(&r), 100.0);
        assert!((polygon_perimeter(&s) - 40.0).abs() < 1e-9);
    }

    #[test]
    fn centroid_of_square() {
        let s = square(10.0);
        let c = polygon_centroid(&s);
        assert!((c.x - 5.0).abs() < 1e-9);
        assert!((c.y - 5.0).abs() < 1e-9);
    }

    #[test]
    fn orientation_and_containment() {
        let s = square(10.0);
        assert!(point_in_polygon(Vec2::new(5.0, 5.0), &s));
        assert!(!point_in_polygon(Vec2::new(15.0, 5.0), &s));
        assert!(!point_in_polygon(Vec2::new(-1.0, 5.0), &s));
        // A point on an edge is allowed either way, but must not panic.
        let _ = point_in_polygon(Vec2::new(0.0, 5.0), &s);
    }

    #[test]
    fn hole_winding() {
        let outer = square(10.0);
        let mut hole = vec![
            Vec2::new(2.0, 2.0),
            Vec2::new(2.0, 8.0),
            Vec2::new(8.0, 8.0),
            Vec2::new(8.0, 2.0),
        ];
        assert!(signed_area(&hole) < 0.0);
        let region = vec![outer, hole.clone()];
        assert!(point_in_region(Vec2::new(1.0, 5.0), &region));
        assert!(!point_in_region(Vec2::new(5.0, 5.0), &region));
        assert!((region_area(&region) - 64.0).abs() < 1e-9);
        assert!(!point_in_region(Vec2::new(20.0, 5.0), &region));
        make_ccw(&mut hole);
        assert!(signed_area(&hole) > 0.0);
    }

    #[test]
    fn spans_of_square() {
        let s = square(10.0);
        let spans = region_spans(5.0, std::slice::from_ref(&s));
        assert_eq!(spans.len(), 1);
        assert!((spans[0].0 - 0.0).abs() < 1e-9);
        assert!((spans[0].1 - 10.0).abs() < 1e-9);
        assert!(region_spans(11.0, &[s]).is_empty());
    }

    #[test]
    fn spans_with_hole() {
        let outer = square(10.0);
        let mut hole = vec![
            Vec2::new(2.0, 2.0),
            Vec2::new(2.0, 8.0),
            Vec2::new(8.0, 8.0),
            Vec2::new(8.0, 2.0),
        ];
        make_cw(&mut hole);
        let spans = region_spans(5.0, &[outer, hole]);
        assert_eq!(spans.len(), 2);
        assert!((spans[0].1 - 2.0).abs() < 1e-9);
        assert!((spans[1].0 - 8.0).abs() < 1e-9);
    }

    #[test]
    fn dedup_and_collinear() {
        let mut pts = vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(0.0, 0.0),
            Vec2::new(5.0, 0.0),
            Vec2::new(10.0, 0.0),
            Vec2::new(10.0, 10.0),
            Vec2::new(0.0, 10.0),
        ];
        assert_eq!(dedup_points(&mut pts, 1e-9), 1);
        let removed = remove_collinear(&mut pts, 1e-9);
        assert_eq!(removed, 1);
        assert_eq!(pts.len(), 4);
    }

    #[test]
    fn self_intersection_detection() {
        let s = square(10.0);
        assert!(!self_intersects(&s));
        let bowtie = vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(10.0, 10.0),
            Vec2::new(10.0, 0.0),
            Vec2::new(0.0, 10.0),
        ];
        assert!(self_intersects(&bowtie));
        assert_eq!(count_self_intersections(&bowtie, 10), 1);
    }

    #[test]
    fn segment_intersection_points() {
        let p = segment_intersection(
            Vec2::new(0.0, 0.0),
            Vec2::new(10.0, 10.0),
            Vec2::new(0.0, 10.0),
            Vec2::new(10.0, 0.0),
        )
        .unwrap();
        assert!(p.approx_eq(Vec2::new(5.0, 5.0), 1e-9));
        assert!(segment_intersection(
            Vec2::new(0.0, 0.0),
            Vec2::new(1.0, 1.0),
            Vec2::new(0.0, 1.0),
            Vec2::new(1.0, 2.0)
        )
        .is_none());
    }

    #[test]
    fn simplification_keeps_shape() {
        let mut pts = Vec::new();
        for i in 0..100 {
            let a = i as f64 / 100.0 * std::f64::consts::TAU;
            pts.push(Vec2::new(a.cos() * 10.0, a.sin() * 10.0));
        }
        let simple = simplify_closed(&pts, 0.05);
        assert!(simple.len() < pts.len());
        assert!(simple.len() >= 8);
        assert!(polygon_area(&simple) > 300.0);
    }

    #[test]
    fn triangulation_covers_area() {
        let s = square(10.0);
        let tris = triangulate(&s);
        assert_eq!(tris.len(), 2);
        let total: f64 = tris
            .iter()
            .map(|t| {
                let a = s[t[0]];
                let b = s[t[1]];
                let c = s[t[2]];
                (b - a).cross(c - a).abs() * 0.5
            })
            .sum();
        assert!((total - 100.0).abs() < 1e-9);
    }

    #[test]
    fn canonicalize_is_stable() {
        let mut pts = square(1.0);
        canonicalize(&mut pts);
        assert_eq!(pts[0], Vec2::new(0.0, 0.0));
    }

    #[test]
    fn distance_helpers() {
        assert!((distance_to_segment(Vec2::new(5.0, 5.0), Vec2::ZERO, Vec2::new(10.0, 0.0)) - 5.0).abs() < 1e-9);
        let s = square(10.0);
        assert!((distance_to_boundary(Vec2::new(5.0, 5.0), &s) - 5.0).abs() < 1e-9);
    }
}
