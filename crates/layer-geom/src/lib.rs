//! Layer geometry primitives: vectors, bounds and polygon utilities.
//!
//! All geometry is `f64`. The crate is deliberately dependency free.

pub mod aabb;
pub mod poly;
pub mod rng;
pub mod vec;

pub use aabb::Aabb;
pub use poly::{
    point_in_polygon, point_in_region, polygon_area, polygon_perimeter, signed_area,
};
pub use rng::{fnv1a, Rng};
pub use vec::{Vec2, Vec3};

/// Small epsilon used for point welding on imported meshes, in millimetres.
pub const WELD_EPS: f64 = 1.0e-5;

/// Default tolerance for 2D contour operations, in millimetres.
pub const GEOM_EPS: f64 = 1.0e-7;
