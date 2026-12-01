//! Mesh loading (placeholder during scaffolding).

use crate::mesh::Mesh;

/// Supported input formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeshFormat {
    StlBinary,
    StlAscii,
    Obj,
}

/// Hard limits applied to every parse.
#[derive(Debug, Clone, Copy)]
pub struct LoadLimits {
    pub max_triangles: usize,
    pub max_bytes: usize,
}

impl Default for LoadLimits {
    fn default() -> Self {
        LoadLimits {
            max_triangles: 5_000_000,
            max_bytes: 256 * 1024 * 1024,
        }
    }
}

/// A loading error. Never contains allocation-sized payloads from the input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadError {
    TooLarge,
    Empty,
    Malformed(String),
    Unsupported(String),
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LoadError::TooLarge => write!(f, "input exceeds configured limits"),
            LoadError::Empty => write!(f, "input contains no triangles"),
            LoadError::Malformed(s) => write!(f, "malformed input: {s}"),
            LoadError::Unsupported(s) => write!(f, "unsupported input: {s}"),
        }
    }
}

impl std::error::Error for LoadError {}

/// Load a mesh, auto-detecting the format.
pub fn load_mesh(_data: &[u8]) -> Result<(Mesh, MeshFormat), LoadError> {
    Err(LoadError::Unsupported("loader not implemented yet".into()))
}
