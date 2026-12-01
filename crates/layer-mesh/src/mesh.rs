//! Indexed triangle mesh.

/// An indexed triangle mesh in millimetres.
#[derive(Debug, Clone, Default)]
pub struct Mesh {
    pub vertices: Vec<layer_geom::Vec3>,
    pub triangles: Vec<[u32; 3]>,
}
