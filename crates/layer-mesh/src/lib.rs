//! STL/OBJ mesh loading, topology repair and volume analysis.

pub mod load;
pub mod mesh;
pub mod repair;
pub mod shapes;

pub use load::{
    detect_format, encode_obj, encode_stl_binary, load_mesh, load_mesh_named, load_mesh_with, load_obj,
    load_stl_ascii, load_stl_binary, LoadError, LoadLimits, MeshFormat,
};
pub use mesh::{boundary_loops, Mesh, MeshBuilder};
pub use repair::{
    fill_boundary_holes, health, remove_non_manifold_faces, repair, MeshHealth, RepairOptions,
    RepairReport,
};
