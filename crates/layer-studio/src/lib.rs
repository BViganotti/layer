//! Loopback HTTP/SSE studio with embedded assets.

pub mod assets;
pub mod json;

pub use json::{parse as parse_json, JsonError, Value as JsonValue};
