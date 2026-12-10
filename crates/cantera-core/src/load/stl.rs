use crate::error::{CanteraError, Result};
use crate::mesh::{Material, Mesh};
use glam::Vec3;
use std::fs::File;
use std::io::BufReader;
use std::path::Path;

/// Reads an ASCII or binary STL into a single-material gray mesh.
pub(crate) fn load_stl(path: &Path) -> Result<Mesh> {
    let mut reader = BufReader::new(File::open(path)?);
    let stl = stl_io::read_stl(&mut reader).map_err(|e| CanteraError::Parse {
        format: "stl".into(),
        msg: e.to_string(),
    })?;
    Ok(Mesh {
        positions: stl
            .vertices
            .iter()
            .map(|v| Vec3::new(v[0], v[1], v[2]))
            .collect(),
        uvs: None,
        colors: None,
        triangles: stl
            .faces
            .iter()
            .map(|f| f.vertices.map(|i| i as u32))
            .collect(),
        tri_material: vec![0; stl.faces.len()],
        materials: vec![Material {
            base_color: [0.5, 0.5, 0.5, 1.0],
            texture: None,
        }],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;
    use stl_io::{Normal, Triangle, Vertex};

    #[path = "../../../../tests/common/mod.rs"]
    #[allow(clippy::duplicate_mod)]
    mod common;

    fn assert_gray_triangle(mesh: &Mesh) {
        assert_eq!(mesh.triangles.len(), 1);
        assert_eq!(mesh.tri_material, vec![0]);
        assert_eq!(mesh.materials.len(), 1);
        assert_eq!(mesh.materials[0].base_color, [0.5, 0.5, 0.5, 1.0]);
        assert!(mesh.materials[0].texture.is_none());
        assert!(mesh.uvs.is_none());
        assert!(mesh.colors.is_none());
    }

    #[test]
    fn stl_triangle_loads() {
        let dir = tempfile::tempdir().unwrap();
        let mesh = load_stl(&common::write_tri_stl(dir.path())).unwrap();
        assert_gray_triangle(&mesh);
        assert_eq!(mesh.positions.len(), 3);
    }

    #[test]
    fn binary_stl_loads() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bin.stl");
        let tri = Triangle {
            normal: Normal::new([0.0, 0.0, 1.0]),
            vertices: [
                Vertex::new([0.0, 0.0, 0.0]),
                Vertex::new([2.0, 0.0, 0.0]),
                Vertex::new([0.0, 2.0, 0.0]),
            ],
        };
        stl_io::write_stl(&mut File::create(&path).unwrap(), [tri].iter()).unwrap();
        let mesh = load_stl(&path).unwrap();
        assert_gray_triangle(&mesh);
        assert!(mesh.positions.iter().any(|p| p.x == 2.0));
    }
}
