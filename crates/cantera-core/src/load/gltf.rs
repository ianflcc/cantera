use crate::error::{CanteraError, Result};
use crate::mesh::{Material, Mesh, Texture};
use crate::report::{Report, Warning};
use ::gltf::image::{Data, Format};
use ::gltf::material::AlphaMode;
use ::gltf::Document;
use glam::{Mat4, Vec2, Vec3};
use std::path::Path;

const WHITE: [f32; 4] = [1.0; 4];
const DEFAULT_GRAY: [f32; 4] = [0.5, 0.5, 0.5, 1.0];

fn parse_err(msg: impl ToString) -> CanteraError {
    CanteraError::Parse {
        format: "gltf".into(),
        msg: msg.to_string(),
    }
}

/// Decodes a glTF image into 8-bit RGBA; 16-bit channels keep their high byte.
fn to_texture(img: &Data, opaque: bool) -> Option<Texture> {
    let (channels, bytes) = match img.format {
        Format::R8 => (1, 1),
        Format::R8G8 => (2, 1),
        Format::R8G8B8 => (3, 1),
        Format::R8G8B8A8 => (4, 1),
        Format::R16 => (1, 2),
        Format::R16G16 => (2, 2),
        Format::R16G16B16 => (3, 2),
        Format::R16G16B16A16 => (4, 2),
        _ => return None,
    };
    let rgba = img
        .pixels
        .chunks_exact(channels * bytes)
        .map(|px| {
            let c = |i: usize| px[i * bytes + bytes - 1];
            let (rgb, a) = match channels {
                1 => ([c(0); 3], 255),
                2 => ([c(0); 3], c(1)),
                3 => ([c(0), c(1), c(2)], 255),
                _ => ([c(0), c(1), c(2)], c(3)),
            };
            [rgb[0], rgb[1], rgb[2], if opaque { 255 } else { a }]
        })
        .collect();
    Some(Texture {
        width: img.width,
        height: img.height,
        rgba,
    })
}

fn convert_materials(doc: &Document, images: &[Data]) -> Vec<Material> {
    doc.materials()
        .map(|m| {
            let pbr = m.pbr_metallic_roughness();
            // The glTF spec says alpha is ignored for OPAQUE materials.
            let opaque = m.alpha_mode() == AlphaMode::Opaque;
            let mut base_color = pbr.base_color_factor();
            if opaque {
                base_color[3] = 1.0;
            }
            let texture = pbr
                .base_color_texture()
                .and_then(|t| images.get(t.texture().source().index()))
                .and_then(|img| to_texture(img, opaque));
            Material {
                base_color,
                texture,
            }
        })
        .collect()
}

struct Builder<'a> {
    doc: &'a Document,
    buffers: &'a [::gltf::buffer::Data],
    report: &'a dyn Report,
    mesh: Mesh,
    uvs: Vec<Vec2>,
    colors: Vec<[f32; 4]>,
    any_uvs: bool,
    any_colors: bool,
    default_material: Option<u32>,
    warned_no_uvs: bool,
}

impl Builder<'_> {
    fn visit(&mut self, node: ::gltf::Node, parent: Mat4) {
        let world = parent * Mat4::from_cols_array_2d(&node.transform().matrix());
        if let Some(mesh) = node.mesh() {
            for primitive in mesh.primitives() {
                self.add_primitive(&primitive, world);
            }
        }
        for child in node.children() {
            self.visit(child, world);
        }
    }

    fn add_primitive(&mut self, primitive: &::gltf::Primitive, world: Mat4) {
        if primitive.mode() != ::gltf::mesh::Mode::Triangles {
            return;
        }
        let reader = primitive.reader(|b| self.buffers.get(b.index()).map(|d| &d.0[..]));
        let Some(positions) = reader.read_positions() else {
            return;
        };
        let offset = self.mesh.positions.len() as u32;
        self.mesh
            .positions
            .extend(positions.map(|p| world.transform_point3(Vec3::from(p))));
        let n = self.mesh.positions.len() - offset as usize;

        let uvs = reader.read_tex_coords(0).map(|t| t.into_f32());
        let material = match primitive.material().index() {
            Some(i) => i as u32,
            None => *self.default_material.get_or_insert_with(|| {
                self.mesh.materials.push(Material {
                    base_color: DEFAULT_GRAY,
                    texture: None,
                });
                (self.mesh.materials.len() - 1) as u32
            }),
        };
        let textured = self
            .mesh
            .materials
            .get(material as usize)
            .is_some_and(|m| m.texture.is_some());
        match uvs {
            Some(uvs) => {
                self.any_uvs = true;
                self.uvs.extend(uvs.map(Vec2::from));
            }
            None => {
                if textured && !self.warned_no_uvs {
                    self.warned_no_uvs = true;
                    self.report.warn(Warning::NoUvs);
                }
                self.uvs.extend(std::iter::repeat(Vec2::ZERO).take(n));
            }
        }
        match reader.read_colors(0) {
            Some(colors) => {
                self.any_colors = true;
                self.colors.extend(colors.into_rgba_f32());
            }
            None => self.colors.extend(std::iter::repeat(WHITE).take(n)),
        }

        let indices: Vec<u32> = match reader.read_indices() {
            Some(i) => i.into_u32().collect(),
            None => (0..n as u32).collect(),
        };
        for tri in indices.chunks_exact(3) {
            self.mesh
                .triangles
                .push([tri[0] + offset, tri[1] + offset, tri[2] + offset]);
            self.mesh.tri_material.push(material);
        }
    }
}

pub(crate) fn load_gltf(path: &Path, report: &dyn Report) -> Result<Mesh> {
    let (doc, buffers, images) = ::gltf::import(path).map_err(parse_err)?;
    let mut b = Builder {
        doc: &doc,
        buffers: &buffers,
        report,
        mesh: Mesh {
            positions: Vec::new(),
            uvs: None,
            colors: None,
            triangles: Vec::new(),
            tri_material: Vec::new(),
            materials: convert_materials(&doc, &images),
        },
        uvs: Vec::new(),
        colors: Vec::new(),
        any_uvs: false,
        any_colors: false,
        default_material: None,
        warned_no_uvs: false,
    };
    let scene = b.doc.default_scene().or_else(|| b.doc.scenes().next());
    for node in scene.into_iter().flat_map(|s| s.nodes()) {
        b.visit(node, Mat4::IDENTITY);
    }
    let mut mesh = b.mesh;
    mesh.uvs = b.any_uvs.then_some(b.uvs);
    mesh.colors = b.any_colors.then_some(b.colors);
    Ok(mesh)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::{CollectReport, NoReport, Warning};
    use glam::{Vec2, Vec3};

    #[path = "../../../../tests/common/mod.rs"]
    mod common;
    use common::{GlbPrim, GlbSpec};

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

    fn prim(material: usize, colors: bool) -> GlbPrim {
        GlbPrim { material, colors }
    }

    #[test]
    fn glb_cube_loads() {
        let dir = tempfile::tempdir().unwrap();
        let path = common::write_cube_glb(dir.path(), 1.0, false);
        let mesh = load_gltf(&path, &NoReport).unwrap();
        assert_eq!(mesh.triangles.len(), 12);
        assert_eq!(bounds(&mesh), (Vec3::ZERO, Vec3::ONE));
    }

    #[test]
    fn glb_node_scale_applied() {
        let dir = tempfile::tempdir().unwrap();
        let path = common::write_cube_glb(dir.path(), 2.0, false);
        let mesh = load_gltf(&path, &NoReport).unwrap();
        let (min, max) = bounds(&mesh);
        assert_eq!(max - min, Vec3::splat(2.0));
    }

    #[test]
    fn glb_parent_translation_applied() {
        let dir = tempfile::tempdir().unwrap();
        let spec = GlbSpec {
            scale: 2.0,
            translation: [10.0, 0.0, -3.0],
            ..GlbSpec::default()
        };
        let mesh = load_gltf(&common::write_glb(dir.path(), &spec), &NoReport).unwrap();
        let (min, max) = bounds(&mesh);
        assert_eq!(min, Vec3::new(10.0, 0.0, -3.0));
        assert_eq!(max, Vec3::new(12.0, 2.0, -1.0));
    }

    #[test]
    fn glb_two_primitives_two_materials() {
        let dir = tempfile::tempdir().unwrap();
        let path = common::write_cube_glb(dir.path(), 1.0, true);
        let mesh = load_gltf(&path, &NoReport).unwrap();
        assert_eq!(mesh.materials.len(), 2);
        assert_eq!(mesh.triangles.len(), 12);
        assert!(mesh.tri_material.contains(&0) && mesh.tri_material.contains(&1));
        assert_eq!(mesh.materials[1].base_color, [0.0, 1.0, 0.0, 1.0]);
    }

    #[test]
    fn glb_vertex_colors() {
        let dir = tempfile::tempdir().unwrap();
        let spec = GlbSpec {
            prims: vec![prim(0, true)],
            ..GlbSpec::default()
        };
        let mesh = load_gltf(&common::write_glb(dir.path(), &spec), &NoReport).unwrap();
        let colors = mesh.colors.expect("COLOR_0");
        assert_eq!(colors.len(), mesh.positions.len());
        assert_eq!(colors[0], [1.0, 0.5, 0.25, 1.0]);
    }

    #[test]
    fn glb_missing_vertex_colors_fill_white() {
        let dir = tempfile::tempdir().unwrap();
        let spec = GlbSpec {
            prims: vec![prim(0, true), prim(1, false)],
            ..GlbSpec::default()
        };
        let mesh = load_gltf(&common::write_glb(dir.path(), &spec), &NoReport).unwrap();
        let colors = mesh.colors.unwrap();
        assert_eq!(colors.len(), mesh.positions.len());
        assert_eq!(colors[0], [1.0, 0.5, 0.25, 1.0]);
        assert_eq!(*colors.last().unwrap(), [1.0; 4]);
    }

    #[test]
    fn glb_texture_decoded_without_flipping_uvs() {
        let dir = tempfile::tempdir().unwrap();
        let spec = GlbSpec {
            texture: true,
            ..GlbSpec::default()
        };
        let mesh = load_gltf(&common::write_glb(dir.path(), &spec), &NoReport).unwrap();
        let tex = mesh.materials[0].texture.as_ref().expect("texture");
        assert_eq!((tex.width, tex.height), (2, 2));
        assert_eq!(tex.rgba[0], [255, 0, 0, 255]);
        // Vertex 1 is (1,0,0) and its uv is (1,0): glTF is already top-left.
        assert_eq!(mesh.uvs.unwrap()[1], Vec2::new(1.0, 0.0));
    }

    #[test]
    fn glb_opaque_material_ignores_texture_alpha() {
        let dir = tempfile::tempdir().unwrap();
        let spec = GlbSpec {
            texture: true,
            texture_alpha: 0,
            ..GlbSpec::default()
        };
        let mesh = load_gltf(&common::write_glb(dir.path(), &spec), &NoReport).unwrap();
        assert_eq!(mesh.materials[0].texture.as_ref().unwrap().rgba[0][3], 255);
    }

    #[test]
    fn glb_mask_material_keeps_texture_alpha() {
        let dir = tempfile::tempdir().unwrap();
        let spec = GlbSpec {
            texture: true,
            texture_alpha: 0,
            alpha_mode: "MASK",
            ..GlbSpec::default()
        };
        let mesh = load_gltf(&common::write_glb(dir.path(), &spec), &NoReport).unwrap();
        assert_eq!(mesh.materials[0].texture.as_ref().unwrap().rgba[0][3], 0);
    }

    #[test]
    fn glb_textured_without_uvs_warns_once() {
        let dir = tempfile::tempdir().unwrap();
        let spec = GlbSpec {
            texture: true,
            uvs: false,
            prims: vec![prim(0, false), prim(0, false)],
            ..GlbSpec::default()
        };
        let report = CollectReport::default();
        let mesh = load_gltf(&common::write_glb(dir.path(), &spec), &report).unwrap();
        assert!(mesh.uvs.is_none());
        assert_eq!(report.warnings(), vec![Warning::NoUvs]);
    }
}
