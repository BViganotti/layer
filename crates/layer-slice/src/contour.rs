//! Segment stitching, contour orientation and nesting.
//!
//! Slice segments are welded at endpoints and walked into closed loops. Each
//! segment is directed so material lies on its left; the walk follows those
//! directions and breaks ties with the smallest left turn. Loop orientation is
//! finally derived from nesting depth: even depth is counter-clockwise solid,
//! odd depth is a clockwise hole.

use crate::plane::Segment;
use layer_geom::poly;
use layer_geom::vec::Vec2;
use std::collections::HashMap;

/// The result of walking a segment soup into loops.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StitchResult {
    pub loops: Vec<Vec<Vec2>>,
    /// Walks that ended at a dead end and could not be closed.
    pub open_chains: usize,
    /// Exact duplicate undirected segments that were skipped.
    pub duplicate_segments: usize,
}

/// A closed contour with nesting metadata.
#[derive(Debug, Clone, PartialEq)]
pub struct Contour {
    pub points: Vec<Vec2>,
    /// Number of contours that contain this one. Even is solid, odd is hole.
    pub depth: usize,
    /// Absolute area in mm^2.
    pub area: f64,
    pub perimeter: f64,
    pub bounds: (Vec2, Vec2),
}

impl Contour {
    pub fn is_hole(&self) -> bool {
        self.depth % 2 == 1
    }

    pub fn is_ccw(&self) -> bool {
        poly::signed_area(&self.points) > 0.0
    }

    pub fn signed_area(&self) -> f64 {
        poly::signed_area(&self.points)
    }

    pub fn contains(&self, p: Vec2) -> bool {
        poly::point_in_polygon(p, &self.points)
    }

    pub fn width(&self) -> f64 {
        self.bounds.1.x - self.bounds.0.x
    }

    pub fn height(&self) -> f64 {
        self.bounds.1.y - self.bounds.0.y
    }

    /// Canonical form for tests and hashing.
    pub fn canonical_key(&self) -> (usize, u64, u64) {
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        for p in &self.points {
            h ^= p.x.to_bits();
            h = h.wrapping_mul(0x1000_0000_01b3);
            h ^= p.y.to_bits();
            h = h.wrapping_mul(0x1000_0000_01b3);
        }
        (self.points.len(), self.area.to_bits(), h)
    }
}

struct WeldGrid {
    points: Vec<Vec2>,
    cells: HashMap<(i64, i64), Vec<u32>>,
    cell: f64,
    tol: f64,
}

impl WeldGrid {
    fn new(tol: f64) -> Self {
        let tol = tol.max(1e-12);
        WeldGrid {
            points: Vec::new(),
            cells: HashMap::new(),
            cell: tol * 2.0,
            tol,
        }
    }

    fn add(&mut self, p: Vec2) -> u32 {
        let k = (
            (p.x / self.cell).round() as i64,
            (p.y / self.cell).round() as i64,
        );
        let mut found = None;
        'search: for dx in -1..=1 {
            for dy in -1..=1 {
                if let Some(list) = self.cells.get(&(k.0 + dx, k.1 + dy)) {
                    for &id in list {
                        if self.points[id as usize].distance(p) <= self.tol {
                            found = Some(id);
                            break 'search;
                        }
                    }
                }
            }
        }
        match found {
            Some(id) => id,
            None => {
                let id = self.points.len() as u32;
                self.points.push(p);
                self.cells.entry(k).or_default().push(id);
                id
            }
        }
    }
}

/// Stitch segments into closed loops.
///
/// Slice segments are directed so that material lies on their left. The walk
/// follows directed edges and, where several edges leave one vertex, takes the
/// smallest positive left turn. That keeps loops that touch at a vertex
/// separate. Edges left over from inconsistent or missing orientation are
/// stitched in a second undirected pass and later re-oriented by nesting.
pub fn stitch(segments: &[Segment], tol: f64) -> StitchResult {
    let mut result = StitchResult::default();
    if segments.is_empty() {
        return result;
    }
    let tol = tol.max(1e-12);
    let mut weld = WeldGrid::new(tol);
    let mut edges: Vec<(u32, u32)> = Vec::with_capacity(segments.len());
    let mut seen_dir: HashMap<(u32, u32), ()> = HashMap::new();
    for s in segments {
        if !s.a.is_finite() || !s.b.is_finite() || s.length() <= tol {
            continue;
        }
        let a = weld.add(s.a);
        let b = weld.add(s.b);
        if a == b {
            continue;
        }
        if seen_dir.insert((a, b), ()).is_some() {
            result.duplicate_segments += 1;
            continue;
        }
        edges.push((a, b));
    }
    if edges.is_empty() {
        return result;
    }
    let npoints = weld.points.len();
    let mut outgoing: Vec<Vec<u32>> = vec![Vec::new(); npoints];
    let mut undirected: Vec<Vec<u32>> = vec![Vec::new(); npoints];
    for (i, &(a, b)) in edges.iter().enumerate() {
        outgoing[a as usize].push(i as u32);
        undirected[a as usize].push(i as u32);
        undirected[b as usize].push(i as u32);
    }
    for list in outgoing.iter_mut().chain(undirected.iter_mut()) {
        list.sort_unstable();
    }
    let mut used = vec![false; edges.len()];

    // Pass 1: directed walks.
    for start in 0..edges.len() {
        if used[start] {
            continue;
        }
        let (start_point, first_next) = edges[start];
        used[start] = true;
        let mut loop_pts = vec![weld.points[start_point as usize]];
        let mut prev = start_point;
        let mut cur = first_next;
        let mut closed = false;
        let mut guard = 0usize;
        while guard <= edges.len() + 1 {
            guard += 1;
            if cur == start_point {
                closed = true;
                break;
            }
            let p = weld.points[cur as usize];
            loop_pts.push(p);
            let din = (p - weld.points[prev as usize]).normalized();
            let mut best: Option<(u32, f64)> = None;
            for &e in &outgoing[cur as usize] {
                if used[e as usize] {
                    continue;
                }
                let (a, b) = edges[e as usize];
                let other = if a == cur { b } else { a };
                // An edge whose stored direction points into this vertex is
                // traversed against its winding; keep it as a last resort.
                if a != cur {
                    continue;
                }
                let dout = (weld.points[other as usize] - p).normalized();
                let mut angle = din.cross(dout).atan2(din.dot(dout));
                if angle < -1e-12 {
                    angle += std::f64::consts::TAU;
                }
                if angle < 0.0 {
                    angle = 0.0;
                }
                match best {
                    Some((_, ba)) if ba <= angle => {}
                    _ => best = Some((e, angle)),
                }
            }
            match best {
                Some((e, _)) => {
                    used[e as usize] = true;
                    let (_, b) = edges[e as usize];
                    prev = cur;
                    cur = b;
                }
                None => break,
            }
        }
        if closed {
            finish_loop(&mut loop_pts, tol, &mut result.loops);
        } else {
            result.open_chains += 1;
        }
    }

    // Pass 2: undirected walks for any edges the directed pass could not use.
    for start in 0..edges.len() {
        if used[start] {
            continue;
        }
        let (sa, sb) = edges[start];
        used[start] = true;
        let start_point = sa;
        let mut prev = sa;
        let mut cur = sb;
        let mut loop_pts = vec![weld.points[sa as usize]];
        let mut closed = false;
        let mut guard = 0usize;
        while guard <= edges.len() + 1 {
            guard += 1;
            if cur == start_point {
                closed = true;
                break;
            }
            let p = weld.points[cur as usize];
            loop_pts.push(p);
            let din = (p - weld.points[prev as usize]).normalized();
            let mut best: Option<(u32, f64)> = None;
            for &e in &undirected[cur as usize] {
                if used[e as usize] {
                    continue;
                }
                let (a, b) = edges[e as usize];
                let other = if a == cur { b } else { a };
                let dout = (weld.points[other as usize] - p).normalized();
                let angle = din.cross(dout).atan2(din.dot(dout)).abs();
                match best {
                    Some((_, ba)) if ba <= angle => {}
                    _ => best = Some((e, angle)),
                }
            }
            match best {
                Some((e, _)) => {
                    used[e as usize] = true;
                    let (a, b) = edges[e as usize];
                    let other = if a == cur { b } else { a };
                    prev = cur;
                    cur = other;
                }
                None => break,
            }
        }
        if closed {
            finish_loop(&mut loop_pts, tol, &mut result.loops);
        } else {
            result.open_chains += 1;
        }
    }

    result.loops.sort_by(|a, b| {
        let (a0, a1) = poly::bounds_2d(a);
        let (b0, b1) = poly::bounds_2d(b);
        a0.x
            .total_cmp(&b0.x)
            .then(a0.y.total_cmp(&b0.y))
            .then(a1.x.total_cmp(&b1.x))
            .then(a1.y.total_cmp(&b1.y))
            .then(a[0].x.total_cmp(&b[0].x))
            .then(a[0].y.total_cmp(&b[0].y))
    });
    result
}

fn finish_loop(loop_pts: &mut Vec<Vec2>, tol: f64, out: &mut Vec<Vec<Vec2>>) {
    if loop_pts.len() >= 2 {
        let first = loop_pts[0];
        while loop_pts.len() > 1 && loop_pts.last() == Some(&first) {
            loop_pts.pop();
        }
    }
    if loop_pts.len() < 3 {
        return;
    }
    poly::dedup_points(loop_pts, tol);
    poly::remove_collinear(loop_pts, tol * 0.1);
    if loop_pts.len() >= 3 && poly::polygon_area(loop_pts) > tol * tol {
        out.push(loop_pts.clone());
    }
}

/// Find a point strictly inside a polygon, for nesting tests.
///
/// The point is placed just inside an edge rather than at the centroid: a
/// centroid can fall inside a nested hole and would then misclassify the
/// contour's nesting depth.
pub fn interior_point(poly: &[Vec2]) -> Vec2 {
    let (lo, hi) = poly::bounds_2d(poly);
    let min_dim = (hi.x - lo.x).min(hi.y - lo.y).abs();
    let delta = (min_dim * 1e-4).clamp(1e-7, 0.001);
    let n = poly.len();
    if n >= 3 {
        let step = (n / 64).max(1);
        let mut i = 0;
        while i < n {
            let a = poly[i];
            let b = poly[(i + 1) % n];
            let m = a.lerp(b, 0.5);
            let e = (b - a).normalized();
            let normal = Vec2::new(-e.y, e.x);
            for dir in [1.0, -1.0] {
                let p = m + normal * (delta * dir);
                if p.is_finite() && poly::point_in_polygon(p, poly) {
                    return p;
                }
            }
            i += step;
        }
    }
    // Fallbacks for very thin or self-touching polygons.
    let cy = (lo.y + hi.y) * 0.5;
    let candidates = [
        cy,
        lo.y + (hi.y - lo.y) * 0.37,
        lo.y + (hi.y - lo.y) * 0.63,
        lo.y + (hi.y - lo.y) * 0.23,
        lo.y + (hi.y - lo.y) * 0.77,
    ];
    let mut best: Option<(f64, Vec2)> = None;
    let single = poly.to_vec();
    for y in candidates {
        if !y.is_finite() {
            continue;
        }
        for (x0, x1) in poly::region_spans(y, std::slice::from_ref(&single)) {
            let w = x1 - x0;
            if w <= 1e-12 {
                continue;
            }
            let p = Vec2::new((x0 + x1) * 0.5, y);
            if poly::winding_number(p, poly) != 0 {
                match best {
                    Some((bw, _)) if bw >= w => {}
                    _ => best = Some((w, p)),
                }
            }
        }
    }
    if let Some((_, p)) = best {
        return p;
    }
    poly::polygon_centroid(poly)
}

/// Orient and sort loops into contours using nesting depth.
pub fn make_contours(loops: &[Vec<Vec2>], min_area: f64) -> Vec<Contour> {
    let mut prepared: Vec<Vec<Vec2>> = Vec::new();
    for l in loops {
        let mut pts = l.clone();
        poly::dedup_points(&mut pts, 1e-9);
        poly::remove_collinear(&mut pts, 1e-10);
        if pts.len() >= 3 && poly::polygon_area(&pts) > min_area {
            prepared.push(pts);
        }
    }
    let interior: Vec<Vec2> = prepared.iter().map(|l| interior_point(l)).collect();
    let mut out = Vec::with_capacity(prepared.len());
    for (i, pts) in prepared.iter().enumerate() {
        let mut depth = 0usize;
        for (j, l) in prepared.iter().enumerate() {
            if i != j && poly::point_in_polygon(interior[i], l) {
                depth += 1;
            }
        }
        let mut contour_points = pts.clone();
        if depth % 2 == 0 {
            poly::make_ccw(&mut contour_points);
        } else {
            poly::make_cw(&mut contour_points);
        }
        poly::canonicalize(&mut contour_points);
        let area = poly::polygon_area(&contour_points);
        let perimeter = poly::polygon_perimeter(&contour_points);
        let bounds = poly::bounds_2d(&contour_points);
        out.push(Contour {
            points: contour_points,
            depth,
            area,
            perimeter,
            bounds,
        });
    }
    out.sort_by(|a, b| {
        a.depth
            .cmp(&b.depth)
            .then(b.area.total_cmp(&a.area))
            .then(a.bounds.0.x.total_cmp(&b.bounds.0.x))
            .then(a.bounds.0.y.total_cmp(&b.bounds.0.y))
            .then(a.points[0].x.total_cmp(&b.points[0].x))
            .then(a.points[0].y.total_cmp(&b.points[0].y))
    });
    out
}

/// Check one contour for self-intersections, bounded.
pub fn self_intersections(c: &Contour, limit: usize) -> usize {
    poly::count_self_intersections(&c.points, limit)
}

/// Check a layer for any self-intersecting boundary.
pub fn layer_self_intersections(layer: &[Contour], limit: usize) -> usize {
    let mut n = 0;
    for c in layer {
        n += self_intersections(c, limit.saturating_sub(n).max(1));
        if n >= limit {
            break;
        }
    }
    n
}

/// Total signed area of a contour set (outer positive, holes negative).
pub fn signed_region_area(contours: &[Contour]) -> f64 {
    contours.iter().map(|c| c.signed_area()).sum()
}

/// Whether the oriented contours form a valid material region: no contour
/// self-intersects and the outer winding is positive.
pub fn region_is_clean(contours: &[Contour]) -> bool {
    contours.iter().all(|c| {
        c.points.len() >= 3
            && c.points.iter().all(|p| p.is_finite())
            && poly::count_self_intersections(&c.points, 1) == 0
            && c.area > 0.0
    }) && contours
        .iter()
        .filter(|c| !c.is_hole())
        .all(|c| c.is_ccw())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square_segments(x: f64, y: f64, s: f64, reversed: bool) -> Vec<Segment> {
        let p = [
            Vec2::new(x, y),
            Vec2::new(x + s, y),
            Vec2::new(x + s, y + s),
            Vec2::new(x, y + s),
        ];
        let mut out = Vec::new();
        for i in 0..4 {
            let a = p[i];
            let b = p[(i + 1) % 4];
            out.push(if reversed {
                Segment { a: b, b: a }
            } else {
                Segment { a, b }
            });
        }
        out
    }

    #[test]
    fn stitches_square_either_direction() {
        for rev in [false, true] {
            let r = stitch(&square_segments(0.0, 0.0, 10.0, rev), 1e-6);
            assert_eq!(r.open_chains, 0);
            assert_eq!(r.loops.len(), 1);
            assert!((poly::polygon_area(&r.loops[0]) - 100.0).abs() < 1e-9);
        }
    }

    #[test]
    fn stitches_shuffled_segments() {
        let mut segs = square_segments(0.0, 0.0, 5.0, false);
        segs.swap(0, 2);
        segs.swap(1, 3);
        let r = stitch(&segs, 1e-6);
        assert_eq!(r.loops.len(), 1);
        assert!((poly::polygon_area(&r.loops[0]) - 25.0).abs() < 1e-9);
    }

    #[test]
    fn open_chain_is_reported() {
        let segs = vec![
            Segment {
                a: Vec2::new(0.0, 0.0),
                b: Vec2::new(10.0, 0.0),
            },
            Segment {
                a: Vec2::new(10.0, 0.0),
                b: Vec2::new(10.0, 10.0),
            },
        ];
        let r = stitch(&segs, 1e-6);
        assert_eq!(r.open_chains, 1);
        assert!(r.loops.is_empty());
    }

    #[test]
    fn duplicate_segments_are_skipped() {
        let mut segs = square_segments(0.0, 0.0, 2.0, false);
        segs.push(segs[0]);
        let r = stitch(&segs, 1e-6);
        assert_eq!(r.duplicate_segments, 1);
        assert_eq!(r.loops.len(), 1);
    }

    #[test]
    fn make_contours_orients_outer_ccw() {
        let loops = vec![vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(0.0, 10.0),
            Vec2::new(10.0, 10.0),
            Vec2::new(10.0, 0.0),
        ]];
        let cs = make_contours(&loops, 1e-6);
        assert_eq!(cs.len(), 1);
        assert!(cs[0].is_ccw());
        assert!(!cs[0].is_hole());
        assert!((cs[0].area - 100.0).abs() < 1e-9);
    }

    #[test]
    fn nesting_marks_holes() {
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
        let cs = make_contours(&loops, 1e-6);
        assert_eq!(cs.len(), 2);
        assert_eq!(cs[0].depth, 0);
        assert!(cs[0].is_ccw());
        assert_eq!(cs[1].depth, 1);
        assert!(cs[1].is_hole());
        assert!(cs[1].signed_area() < 0.0);
        assert!((signed_region_area(&cs) - 300.0).abs() < 1e-9);
    }

    #[test]
    fn interior_points_are_inside() {
        let square = vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(10.0, 0.0),
            Vec2::new(10.0, 10.0),
            Vec2::new(0.0, 10.0),
        ];
        let p = interior_point(&square);
        assert!(poly::point_in_polygon(p, &square));
        let l = vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(10.0, 0.0),
            Vec2::new(5.0, 1.0),
            Vec2::new(8.0, 8.0),
            Vec2::new(2.0, 8.0),
        ];
        let p = interior_point(&l);
        assert!(poly::point_in_polygon(p, &l));
    }

    #[test]
    fn touching_squares_stay_separate() {
        // Two squares sharing the corner (10,10).
        let mut segs = square_segments(0.0, 0.0, 10.0, false);
        segs.extend(square_segments(10.0, 10.0, 10.0, false));
        let r = stitch(&segs, 1e-6);
        assert_eq!(r.loops.len(), 2);
        let cs = make_contours(&r.loops, 1e-6);
        assert_eq!(cs.len(), 2);
        assert!(cs.iter().all(|c| !c.is_hole()));
    }

    #[test]
    fn multiple_hole_depths() {
        let loops = vec![
            vec![
                Vec2::new(0.0, 0.0),
                Vec2::new(30.0, 0.0),
                Vec2::new(30.0, 30.0),
                Vec2::new(0.0, 30.0),
            ],
            vec![
                Vec2::new(5.0, 5.0),
                Vec2::new(25.0, 5.0),
                Vec2::new(25.0, 25.0),
                Vec2::new(5.0, 25.0),
            ],
            vec![
                Vec2::new(10.0, 10.0),
                Vec2::new(20.0, 10.0),
                Vec2::new(20.0, 20.0),
                Vec2::new(10.0, 20.0),
            ],
        ];
        let cs = make_contours(&loops, 1e-6);
        assert_eq!(cs.len(), 3);
        let depths: Vec<usize> = cs.iter().map(|c| c.depth).collect();
        assert_eq!(depths, vec![0, 1, 2]);
        assert!(cs[2].is_ccw());
        assert!(cs[2].is_hole() == false);
        assert!(region_is_clean(&cs));
    }
}
