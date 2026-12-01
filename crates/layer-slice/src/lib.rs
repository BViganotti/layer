//! Plane slicing, contour stitching, nesting and polygon offsetting.

pub mod contour;
pub mod offset;
pub mod plane;

pub use contour::{Contour, StitchResult};
pub use plane::{
    build_contours, plan_layers, slice_mesh, slice_plane, slice_uniform, Layer, Segment,
    SliceError, SliceParams, SlicedModel,
};
