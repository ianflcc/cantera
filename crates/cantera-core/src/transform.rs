use crate::error::{CanteraError, Result};
use crate::mesh::Mesh;
use glam::{UVec3, Vec3};
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Which model axis points up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Up {
    Y,
    Z,
}

/// How big the result should be, in blocks.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum SizeSpec {
    /// Longest side, in blocks.
    Size(u32),
    /// Height (Y), in blocks.
    Height(u32),
    /// Blocks per model unit.
    Scale(f32),
}

/// STL files are conventionally Z-up; everything else is Y-up.
pub fn default_up(path: &Path) -> Up {
    match path.extension().and_then(|e| e.to_str()) {
        Some(e) if e.eq_ignore_ascii_case("stl") => Up::Z,
        _ => Up::Y,
    }
}

/// Proper rotation (no mirroring): `(x, y, z) -> (x, z, -y)`.
pub fn z_up_to_y_up(v: Vec3) -> Vec3 {
    Vec3::new(v.x, v.z, -v.y)
}

fn options_err(msg: &str) -> CanteraError {
    CanteraError::Parse {
        format: "options".into(),
        msg: msg.into(),
    }
}

/// Rotates to Y-up, scales to the requested size and moves the minimum
/// corner to the origin. Returns the grid dimensions in blocks (each >= 1).
pub fn normalize(mesh: &mut Mesh, up: Up, size: SizeSpec) -> Result<UVec3> {
    if matches!(size, SizeSpec::Size(0) | SizeSpec::Height(0)) {
        return Err(options_err("size must be at least 1 block"));
    }
    if let SizeSpec::Scale(s) = size {
        if !(s.is_finite() && s > 0.0) {
            return Err(options_err("scale must be a positive number"));
        }
    }
    let oriented = |p: Vec3| if up == Up::Z { z_up_to_y_up(p) } else { p };

    // Non-finite vertices must not poison the bounding box; the sampler
    // skips the triangles that use them.
    let mut finite = mesh
        .positions
        .iter()
        .map(|&p| oriented(p))
        .filter(|p| p.is_finite());
    let first = finite.next().ok_or(CanteraError::EmptyMesh)?;
    let (min, max) = finite.fold((first, first), |(lo, hi), p| (lo.min(p), hi.max(p)));
    let extent = max - min;

    let scale = match size {
        SizeSpec::Size(n) => {
            if extent.max_element() <= 0.0 {
                return Err(options_err("the model has zero size"));
            }
            n as f32 / extent.max_element()
        }
        SizeSpec::Height(n) => {
            if extent.y <= 0.0 {
                return Err(options_err(
                    "the model has no height; use --size or --scale",
                ));
            }
            n as f32 / extent.y
        }
        SizeSpec::Scale(s) => s,
    };
    if !scale.is_finite() {
        return Err(options_err("the model is too small for the requested size"));
    }

    for p in &mut mesh.positions {
        *p = (oriented(*p) - min) * scale;
    }
    let dim = |e: f32| ((e * scale - 1e-4).ceil().max(1.0)) as u32;
    Ok(UVec3::new(dim(extent.x), dim(extent.y), dim(extent.z)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::Material;

    fn mesh_with(points: &[Vec3]) -> Mesh {
        Mesh {
            positions: points.to_vec(),
            uvs: None,
            colors: None,
            triangles: vec![[0, 1, points.len() as u32 - 1]],
            tri_material: vec![0],
            materials: vec![Material {
                base_color: [0.5, 0.5, 0.5, 1.0],
                texture: None,
            }],
        }
    }

    /// Box with extent (2, 4, 1) whose min corner is not at the origin.
    fn box_mesh() -> Mesh {
        mesh_with(&[Vec3::new(1.0, -2.0, 3.0), Vec3::new(3.0, 2.0, 4.0)])
    }

    fn bounds(mesh: &Mesh) -> (Vec3, Vec3) {
        let min = mesh
            .positions
            .iter()
            .fold(Vec3::splat(f32::MAX), |a, p| a.min(*p));
        let max = mesh
            .positions
            .iter()
            .fold(Vec3::splat(f32::MIN), |a, p| a.max(*p));
        (min, max)
    }

    #[test]
    fn z_up_does_not_mirror() {
        assert_eq!(z_up_to_y_up(Vec3::X), Vec3::X);
        assert_eq!(z_up_to_y_up(Vec3::Y), Vec3::NEG_Z);
        assert_eq!(z_up_to_y_up(Vec3::Z), Vec3::Y);
    }

    #[test]
    fn z_up_makes_z_the_height() {
        let mut mesh = mesh_with(&[Vec3::ZERO, Vec3::new(1.0, 0.0, 4.0)]);
        let dims = normalize(&mut mesh, Up::Z, SizeSpec::Scale(1.0)).unwrap();
        assert_eq!(dims, UVec3::new(1, 4, 1));
    }

    #[test]
    fn size_scales_longest_side() {
        let mut mesh = box_mesh();
        let dims = normalize(&mut mesh, Up::Y, SizeSpec::Size(64)).unwrap();
        assert_eq!(dims, UVec3::new(32, 64, 16));
        let (min, max) = bounds(&mesh);
        assert_eq!(min, Vec3::ZERO);
        assert_eq!(max, Vec3::new(32.0, 64.0, 16.0));
    }

    #[test]
    fn height_scales_y() {
        let mut mesh = box_mesh();
        let dims = normalize(&mut mesh, Up::Y, SizeSpec::Height(10)).unwrap();
        assert_eq!(dims.y, 10);
        assert_eq!(dims, UVec3::new(5, 10, 3)); // z: 1 * 2.5 = 2.5 -> 3
    }

    #[test]
    fn scale_factor() {
        let mut mesh = box_mesh();
        let dims = normalize(&mut mesh, Up::Y, SizeSpec::Scale(3.0)).unwrap();
        assert_eq!(dims, UVec3::new(6, 12, 3));
    }

    #[test]
    fn flat_model_axis_is_one() {
        let mut mesh = mesh_with(&[Vec3::ZERO, Vec3::new(4.0, 0.0, 2.0)]);
        let dims = normalize(&mut mesh, Up::Y, SizeSpec::Size(10)).unwrap();
        assert_eq!(dims, UVec3::new(10, 1, 5));
    }

    #[test]
    fn height_of_flat_model_is_an_error() {
        let mut mesh = mesh_with(&[Vec3::ZERO, Vec3::new(4.0, 0.0, 2.0)]);
        assert!(normalize(&mut mesh, Up::Y, SizeSpec::Height(10)).is_err());
    }

    #[test]
    fn single_point_model_is_an_error() {
        let mut mesh = mesh_with(&[Vec3::ONE, Vec3::ONE]);
        assert!(normalize(&mut mesh, Up::Y, SizeSpec::Size(10)).is_err());
    }

    #[test]
    fn zero_size_rejected() {
        let mut mesh = box_mesh();
        match normalize(&mut mesh, Up::Y, SizeSpec::Size(0)) {
            Err(CanteraError::Parse { format, msg }) => {
                assert_eq!(format, "options");
                assert!(msg.contains("size"), "{msg}");
            }
            other => panic!("unexpected: {other:?}"),
        }
    }

    #[test]
    fn bad_scale_rejected() {
        for bad in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            let mut mesh = box_mesh();
            assert!(
                normalize(&mut mesh, Up::Y, SizeSpec::Scale(bad)).is_err(),
                "scale {bad}"
            );
        }
    }

    #[test]
    fn non_finite_vertices_do_not_poison_bounds() {
        let mut mesh = mesh_with(&[
            Vec3::new(f32::NAN, 0.0, 0.0),
            Vec3::new(1.0, 2.0, 3.0),
            Vec3::new(f32::INFINITY, 0.0, 0.0),
            Vec3::new(3.0, 6.0, 5.0),
        ]);
        let dims = normalize(&mut mesh, Up::Y, SizeSpec::Scale(1.0)).unwrap();
        assert_eq!(dims, UVec3::new(2, 4, 2));
    }

    #[test]
    fn empty_mesh_is_an_error() {
        let mut mesh = mesh_with(&[Vec3::ZERO]);
        mesh.positions.clear();
        assert!(matches!(
            normalize(&mut mesh, Up::Y, SizeSpec::Size(8)),
            Err(CanteraError::EmptyMesh)
        ));
    }

    #[test]
    fn stl_defaults_to_z_up() {
        assert_eq!(default_up(Path::new("a/B.STL")), Up::Z);
        assert_eq!(default_up(Path::new("a.glb")), Up::Y);
        assert_eq!(default_up(Path::new("a.obj")), Up::Y);
    }
}
