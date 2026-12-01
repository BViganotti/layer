//! STL/OBJ mesh loading, topology repair and volume analysis.

pub mod mesh;

pub use mesh::{boundary_loops, Mesh, MeshBuilder};
