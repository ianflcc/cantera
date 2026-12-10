mod gltf;
mod obj;

use crate::error::{CanteraError, Result};
use crate::mesh::Mesh;
use crate::report::Report;
use std::path::Path;

pub(crate) use self::gltf::load_gltf;
pub(crate) use obj::load_obj;

/// Loads a model, dispatching on the lowercase file extension.
pub fn load(path: &Path, report: &dyn Report) -> Result<Mesh> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    let mesh = match ext.as_str() {
        "obj" => load_obj(path, report)?,
        "gltf" | "glb" => load_gltf(path, report)?,
        _ => return Err(CanteraError::UnsupportedFormat(ext)),
    };
    if mesh.triangles.is_empty() {
        return Err(CanteraError::EmptyMesh);
    }
    Ok(mesh)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::NoReport;

    #[test]
    fn unknown_extension() {
        match load(Path::new("x.fbx"), &NoReport) {
            Err(CanteraError::UnsupportedFormat(e)) => assert_eq!(e, "fbx"),
            other => panic!("unexpected: {:?}", other.map(|_| ())),
        }
    }
}
